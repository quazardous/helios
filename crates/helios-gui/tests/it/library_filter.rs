//! The Library's filter as one vault query (`docs/design/library.md`,
//! L4): Helios's own keys and the words of the search field run in the
//! vault, the grid shows what it answers, and the facet counts of the
//! filter show under the toolbar, a click on one adding it to the filter.
//! The folders tree (L5): its counts, a click scoping the grid, each
//! row's menu, and the folder chosen kept with the workspace. The albums
//! (L6): made from the selection, filled and emptied, one undo step each,
//! a click scoping the grid, the album chosen kept with the workspace;
//! smart albums made through their form, their rules set by an agent
//! (nested, undone, a fault refused), scoping the grid the same way. The
//! quick collection: B toggles the selection in and out (one step a
//! press, not while a text field is typed in), its count and the grid's
//! badge follow, `collection:quick` scopes the grid, "Save as album"
//! keeps its photos and empties it or not. The recent filters: those
//! used are listed (deduplicated), pinned, kept across a restart, and
//! Ctrl+Shift+K opens them in the window, not while a text field is typed
//! in. Photos dragged from the grid onto an album or the quick collection
//! go in, one step; a smart album or a set refuses them with the reason.
//! The selection commands (L7): Ctrl+I inverts, Ctrl+Shift+A selects
//! none, the photos of the same day selected; a photo's marks copied and
//! pasted on others, merged or overwriting, written to the vault.
//! "Remove from Library" (L8): Delete takes the selection out through the
//! node, the grid follows, and the step undoes. "Move to Trash…" asks
//! first, then the node's journaled job moves the files to a test trash,
//! a backup's copy refused. Rotate (L9): Ctrl+] and Ctrl+[ turn the
//! selection through the node, the thumbnail is shown turned, and the
//! step undoes. Duplicate (L10): Ctrl+' makes a new head through the
//! node, the grid's badge counts the versions, an agent duplicates the
//! original. RAW+JPEG files paired into one cell and unpaired, each
//! one step undone.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::host::Settle as _;
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_pop::views::library::filter::Filter;
use helios_core::{Bus, ContentHash};
use helios_gui::persist::Persist;
use helios_gui::{Shell, headless, helios_panels, templates};
use helios_shell::commands::Origin;
use helios_storage::{Identity, LastSeen, Volume, VolumeKind};
use helios_template::workspace::Files;
use helios_vault::capture::{CAMERA_MODEL, CAPTURED, FILE_TYPE};
use helios_vault::fields::{LABELS, PICKED, RATING};
use helios_vault::storage::VolumeId;
use helios_vault::{Image, ImageId, Location, Presence, Store};
use helios_vault_sqlite::SqliteStore;
use serde_json::{Value, json};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("helios-filter-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn id(n: u8) -> ImageId {
    ImageId(ContentHash([n; 32]))
}

/// A photo: its id byte, file name, camera, file type, labels, stars.
type Photo = (
    u8,
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
    i64,
);

/// Three photos, the third in a `raw` folder.
const PHOTOS: [Photo; 3] = [
    (1, "a.jpg", "Z 8", "jpg", &["red"], 3),
    (2, "b.jpg", "Z 8", "jpg", &[], 1),
    (3, "c.nef", "R5", "nef", &["red"], 0),
];

/// Where a photo's copy is: the third in `raw`, the others at the top.
fn folder_of(dir: &Path, n: u8) -> PathBuf {
    if n == 3 {
        dir.join("raw")
    } else {
        dir.to_path_buf()
    }
}

fn vault_file(dir: &Path) -> PathBuf {
    vault_with(dir, |n, name| {
        Location::seen(folder_of(dir, n).join(name), 10, 1, 1)
    })
}

/// The photos, each copy where `place` puts it.
fn vault_with(dir: &Path, place: impl Fn(u8, &str) -> Location) -> PathBuf {
    let path = dir.join("vault.db");
    let mut store = SqliteStore::open(&path).unwrap();
    for (n, name, camera, kind, labels, stars) in PHOTOS {
        store
            .add_to_library(&Image {
                id: id(n),
                size: 10,
                partial: ContentHash([n; 32]),
            })
            .unwrap();
        store.put_location(&id(n), &place(n, name)).unwrap();
        for (field, value) in [
            (CAPTURED, json!(u64::from(n) * 100)),
            (CAMERA_MODEL, json!(camera)),
            (FILE_TYPE, json!(kind)),
            (RATING, json!(stars)),
        ] {
            store.set_field(&id(n), field, Some(&value)).unwrap();
        }
        if !labels.is_empty() {
            store
                .set_field(&id(n), LABELS, Some(&json!(labels)))
                .unwrap();
        }
    }
    path
}

/// A workspace made from a built-in template under `root`: its
/// configuration folder and the workspace.
fn workspace(root: &Path) -> (PathBuf, PathBuf) {
    let config = root.join("config");
    let probe = Shell::new(helios_panels(), None);
    let catalogue = templates::catalogue(&probe.template_panels(), probe.specs());
    let created = templates::create_workspace(
        &templates::find("helios.import-cull-dedupe").unwrap(),
        &catalogue,
        &root.join("work"),
        &config,
    )
    .unwrap();
    (config, created.workspace)
}

fn window(root: &Path, path: &Path) -> (Harness<'static, Shell>, Persist<SqliteStore>) {
    let (config, workspace) = workspace(root);
    open(&config, &workspace, path)
}

/// A window on `workspace`, in the Library, filled from the vault at
/// `path`.
fn open(
    config: &Path,
    workspace: &Path,
    path: &Path,
) -> (Harness<'static, Shell>, Persist<SqliteStore>) {
    let mut shell = Shell::builder(helios_panels(), Some(config.join("ui")))
        .workspace(workspace)
        .build();
    shell.load_layout().unwrap();
    shell.open_workspace(config, workspace).unwrap();
    let persist = Persist::new(
        SqliteStore::open(path).unwrap(),
        Arc::new(Bus::new()),
        crate::hooks(),
    );
    persist.fill_library(&mut shell).unwrap();
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.settle();
    h.state_mut()
        .run("view.library", Value::Null, Origin::User)
        .unwrap();
    h.settle();
    h.settle();
    (h, persist)
}

fn grid(h: &Harness<'_, Shell>) -> Vec<String> {
    let library = h.state().library();
    library
        .shown()
        .iter()
        .map(|id| library.entry(id).unwrap().name.clone())
        .collect()
}

/// A few frames, the host's turn between them (as the desktop's loop).
fn settle(h: &mut Harness<'static, Shell>, persist: &mut Persist<SqliteStore>, at: f64) {
    for i in 0..3 {
        h.settle();
        persist.frame_settled(h.state_mut(), at + f64::from(i));
    }
    h.settle();
}

fn filter(h: &mut Harness<'static, Shell>, persist: &mut Persist<SqliteStore>, text: &str) {
    h.state_mut().library_mut().set_filter(Filter::parse(text));
    settle(h, persist, 1.0);
}

#[test]
fn the_filter_runs_in_the_vault_and_its_facets_are_counted() {
    let root = temp("scenario");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"]);
    assert!(h.query_by_label("Camera").is_none(), "no filter: no counts");

    // A camera, quoted for its space: the vault answers.
    filter(&mut h, &mut persist, "camera:\"Z 8\"");
    assert_eq!(grid(&h), ["a.jpg", "b.jpg"]);
    let facets = h.state().library().facets().cloned().unwrap();
    assert_eq!(facets.count("camera", "Z 8"), 2);
    assert_eq!(facets.count("camera", "R5"), 0, "counted in the filter");
    assert_eq!(facets.count("label", "red"), 1);
    assert_eq!(facets.count("file_type", "jpg"), 2);
    assert_eq!(facets.count("presence", "present"), 2);
    // The counts show under the toolbar; a click adds the value.
    h.get_by_label("Camera");
    h.get_by_label("Z 8 2");
    h.get_by_label("red 1").click();
    settle(&mut h, &mut persist, 5.0);
    assert_eq!(grid(&h), ["a.jpg"]);
    assert_eq!(h.state().library().filter().labels.len(), 1);

    // Words, the file type, presence: in the vault too.
    filter(&mut h, &mut persist, "B.J");
    assert_eq!(grid(&h), ["b.jpg"], "a word, whatever its case");
    filter(&mut h, &mut persist, "type:nef");
    assert_eq!(grid(&h), ["c.nef"]);
    filter(&mut h, &mut persist, "presence:missing");
    assert!(grid(&h).is_empty());
    filter(&mut h, &mut persist, "");
    assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"]);
    assert!(h.state().library().facets().is_none());
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_camera_facet_whose_value_holds_spaces_and_quotes_narrows_the_grid() {
    let root = temp("camera-facet");
    let path = vault_file(&root);
    // A camera model as EXIF may write it: doubled spaces, quotes.
    let model = "Z 8  \"II\"";
    SqliteStore::open(&path)
        .unwrap()
        .set_field(&id(1), CAMERA_MODEL, Some(&json!(model)))
        .unwrap();
    let (mut h, mut persist) = window(&root, &path);
    // The red photos: one from each camera, so the counts show both.
    filter(&mut h, &mut persist, "label:red");
    assert_eq!(grid(&h), ["a.jpg", "c.nef"]);
    // The camera line is under the Filters panel's fold: brought into
    // view through AccessKit, then clicked as a user would.
    let row = format!("{model} 1");
    h.get_by_label(&row).scroll_to_me();
    h.settle();
    h.get_by_label(&row).click();
    settle(&mut h, &mut persist, 5.0);
    let after = h.state().library().filter().clone();
    assert_eq!(grid(&h), ["a.jpg"], "the filter after the click: {after:?}");
    // A value without a space narrows the same way.
    filter(&mut h, &mut persist, "label:red");
    h.get_by_label("R5 1").scroll_to_me();
    h.settle();
    h.get_by_label("R5 1").click();
    settle(&mut h, &mut persist, 9.0);
    assert_eq!(grid(&h), ["c.nef"]);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_folders_tree_counts_as_the_vault_and_a_click_scopes_the_grid() {
    let root = temp("folders");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    assert!(
        h.state().library().folder_tree().is_none(),
        "closed: not counted"
    );
    h.get_by_label("Physical").click();
    settle(&mut h, &mut persist, 1.0);
    let volumes = h.state().library().folder_tree().unwrap();
    assert_eq!(volumes.len(), 1, "on no known volume: {volumes:?}");
    assert_eq!((volumes[0].id.as_deref(), volumes[0].count), (None, 3));
    h.get_by_label("Other folders, 3");
    let tree = &volumes[0].folders;
    let top = root.to_string_lossy().into_owned();
    let raw = root.join("raw").to_string_lossy().into_owned();
    assert_eq!(tree.len(), 1, "{tree:?}");
    assert_eq!((tree[0].path.as_str(), tree[0].count), (top.as_str(), 3));
    // A top row draws the chain of folders above the photos, each holding
    // the next alone, as one row: its segments joined by ` / `, as Visual
    // Studio Code's explorer compacts them; its tip, the whole path.
    let chain = root
        .components()
        .filter(|c| !matches!(c, std::path::Component::RootDir))
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(" / ");
    assert_eq!(tree[0].name, chain, "a top row names its whole chain");
    assert_eq!(tree[0].full, top, "its tip, the whole path");
    assert_eq!(tree[0].children.len(), 1);
    let below = &tree[0].children[0];
    assert_eq!(
        (below.path.as_str(), below.name.as_str(), below.count),
        (raw.as_str(), "raw", 1)
    );
    // Each count is what the `folder:` filter selects in the vault.
    for node in [&tree[0], below] {
        let cursor = persist
            .vault()
            .open_cursor(helios_vault::Query {
                folder: Some(node.path.clone()),
                ..helios_vault::Query::default()
            })
            .unwrap();
        persist.vault().close_cursor(cursor.id);
        assert_eq!(cursor.count as u64, node.count, "{}", node.path);
    }

    // A click scopes the grid to the folder; again, to the whole Library.
    h.get_by_label(&format!("{chain}, 3"));
    h.get_by_label("raw, 1").click();
    settle(&mut h, &mut persist, 5.0);
    assert_eq!(grid(&h), ["c.nef"]);
    assert_eq!(h.state().library().folder(), Some(raw.clone()));
    h.get_by_label("raw, 1").click();
    settle(&mut h, &mut persist, 9.0);
    assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"]);
    assert_eq!(h.state().library().folder(), None);
    // The scope keeps the rest of the filter.
    filter(&mut h, &mut persist, "type:jpg");
    h.state_mut().library_mut().set_folder(Some(&top));
    settle(&mut h, &mut persist, 12.0);
    assert_eq!(grid(&h), ["a.jpg", "b.jpg"]);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// A slow source, as the host sees it: the grid's queries taken and
/// said on the bus (`library.fill`), not answered yet. The ids each was
/// given, for the gallery in force.
fn ask_slowly(h: &mut Harness<'static, Shell>) -> Vec<(u64, bool)> {
    let asked = h.state_mut().library_mut().take_queries();
    let main = h.state().library().focused_gallery().to_string();
    let mut out = Vec::new();
    for a in asked.into_iter().filter(|a| a.gallery == main) {
        h.state_mut().library_fill(&a.gallery, a.id, a.fresh);
        out.push((a.id, a.fresh));
    }
    out
}

/// The answer to the query `id`, come when the source got to it: the
/// photos named, through `library.filled`. Whether it was shown.
fn answer_late(h: &mut Harness<'static, Shell>, id: u64, names: &[&str]) -> bool {
    let library = h.state().library();
    let ids: Vec<String> = library
        .entries
        .iter()
        .filter(|e| names.contains(&e.name.as_str()))
        .map(|e| e.id.clone())
        .collect();
    let main = library.focused_gallery().to_string();
    drop(library);
    h.state_mut()
        .library_query_filled(&main, id, helios_vault::Facets::default(), ids)
}

/// A folder chosen empties the grid at once, whatever the source's
/// latency: this computer's folders and another node's alike. The
/// selection is a query on the bus with an id of its own
/// (`library.fill`); its answer names it (`library.filled`), and an
/// older selection's answer come late is dropped, never shown under the
/// new one.
#[test]
fn a_folder_chosen_empties_the_grid_at_once_and_a_late_answer_is_dropped() {
    let root = temp("late-answer");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"]);
    let top = root.to_string_lossy().into_owned();
    let raw = root.join("raw").to_string_lossy().into_owned();
    let node = |path: &str| format!("helios-node:0123456789abcdef/photos/{path}");
    for (source, a, b) in [
        ("this computer", top.clone(), raw.clone()),
        ("a node", node("2024"), node("2024/raw")),
    ] {
        // Folder A: its query asked, the grid empty until it answers.
        h.state_mut().library_mut().set_folder(Some(&a));
        let since = h.state().app().handle().last_event();
        let [(query_a, true)] = ask_slowly(&mut h)[..] else {
            panic!("{source}: one fresh query for A");
        };
        h.settle();
        assert!(grid(&h).is_empty(), "{source}: A asked, nothing shown yet");
        // Folder B before A answered: the grid stays empty.
        h.state_mut().library_mut().set_folder(Some(&b));
        let [(query_b, true)] = ask_slowly(&mut h)[..] else {
            panic!("{source}: one fresh query for B");
        };
        assert_ne!(query_a, query_b, "each query has its own id");
        h.settle();
        assert!(grid(&h).is_empty(), "{source}: B chosen, the grid empty");
        // A's answer comes late: dropped, the grid still empty.
        assert!(!answer_late(&mut h, query_a, &["a.jpg", "b.jpg", "c.nef"]));
        h.settle();
        assert!(grid(&h).is_empty(), "{source}: A's late answer not shown");
        // B's answer: shown.
        assert!(answer_late(&mut h, query_b, &["c.nef"]));
        h.settle();
        assert_eq!(grid(&h), ["c.nef"], "{source}");
        // The bus said each: the fills with their ids, A's answer
        // dropped, B's shown.
        let events = h.state().app().handle().events_since(since);
        let said = |name: &str| -> Vec<Value> {
            events
                .iter()
                .filter(|e| e.name == name)
                .map(|e| e.data.clone())
                .collect()
        };
        let grid_ran = json!([helios_gui::library_changed::GRID]);
        let fills = said(helios_gui::library_changed::FILL);
        assert_eq!(fills.len(), 2, "{source}: {fills:?}");
        assert_eq!(
            (&fills[1]["query"], &fills[1]["ran"]),
            (&json!(query_b), &grid_ran)
        );
        let filled = said(helios_gui::library_changed::FILLED);
        assert_eq!(filled.len(), 2, "{source}: {filled:?}");
        assert_eq!(
            (&filled[0]["query"], &filled[0]["dropped"]),
            (&json!(query_a), &json!(true))
        );
        assert_eq!(
            (&filled[1]["query"], &filled[1]["dropped"]),
            (&json!(query_b), &json!(false))
        );
        // Back to every photo: shown at once, no query.
        h.state_mut().library_mut().set_folder(None);
        assert!(ask_slowly(&mut h).is_empty());
        h.settle();
        assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"]);
    }

    // Through the host: a folder chosen, its fill and answer on the bus.
    let since = h.state().app().handle().last_event();
    h.state_mut().library_mut().set_folder(Some(&raw));
    settle(&mut h, &mut persist, 1.0);
    assert_eq!(grid(&h), ["c.nef"]);
    let events = h.state().app().handle().events_since(since);
    let fill = events
        .iter()
        .find(|e| e.name == helios_gui::library_changed::FILL)
        .expect("the fill said");
    assert_eq!(fill.data["fresh"], json!(true));
    let filled = events
        .iter()
        .find(|e| {
            e.name == helios_gui::library_changed::FILLED && e.data["query"] == fill.data["query"]
        })
        .expect("its answer said");
    assert_eq!(filled.data["dropped"], json!(false));
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The progress of the query `id` of the gallery in force, as the
/// source says it: through `library.progress`. Whether it was kept.
fn progress(h: &mut Harness<'static, Shell>, id: u64, expected: Option<usize>, got: usize) -> bool {
    let main = h.state().library().focused_gallery().to_string();
    h.state_mut()
        .library_progress(&main, id, expected, got, Vec::new())
}

/// What the grid of the gallery in force waits for: its query, the
/// photos expected and received.
fn waits(h: &Harness<'static, Shell>) -> Option<(u64, Option<usize>, usize)> {
    let library = h.state().library();
    let main = library.focused_gallery().to_string();
    library
        .waiting(&main)
        .map(|w| (w.query, w.expected, w.received))
}

/// A new selection's empty grid waits visibly, the same way for this
/// computer's folders and another node's: nothing in the first moment
/// (a quick source shows no loader), then a loader named by what it
/// waits on, until the node counted the photos; the count and each
/// window of ids received are said on the bus (`library.progress`,
/// `{query, expected, received, waiting_on}`), an older query's
/// dropped. A folder on a node not reached shows the offline-node
/// symbol instead of the loader.
#[test]
fn a_new_selection_waits_with_a_delayed_loader_until_its_count() {
    use egui_pop::model::clock::ManualClock;
    let root = temp("waiting");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    let clock = ManualClock::new(100.0);
    egui_pop::core::motion::set_clock(&h.ctx, Some(clock.shared()));
    let cloudy_id = "0123456789abcdef";
    let cloudy = |online: bool| {
        std::collections::HashMap::from([(
            cloudy_id.to_string(),
            helios_gui::library::NodeNote {
                name: "cloudy".into(),
                last_seen: None,
                online,
            },
        )])
    };
    h.state_mut().library_mut().set_nodes(cloudy(true));
    let top = root.to_string_lossy().into_owned();
    let node = |path: &str| format!("helios-node:{cloudy_id}/photos/{path}");
    let mut now = 100.0;
    for (source, folder, said, waiting_on) in [
        (
            "this computer",
            top.clone(),
            "Waiting on this computer",
            Value::Null,
        ),
        ("a node", node("2024"), "Waiting on cloudy", json!("cloudy")),
    ] {
        h.state_mut().library_mut().set_folder(Some(&folder));
        let since = h.state().app().handle().last_event();
        let [(older, true)] = ask_slowly(&mut h)[..] else {
            panic!("{source}: one fresh query");
        };
        // Chosen again before it answered: the first query is older.
        h.state_mut().library_mut().set_folder(None);
        h.state_mut().library_mut().set_folder(Some(&folder));
        let [(query, true)] = ask_slowly(&mut h)[..] else {
            panic!("{source}: one fresh query again");
        };
        h.settle();
        assert!(grid(&h).is_empty(), "{source}: nothing shown yet");
        assert_eq!(waits(&h), Some((query, None, 0)), "{source}");
        assert!(
            h.query_by_label(said).is_none(),
            "{source}: no loader before the delay"
        );
        assert!(
            h.query_by_label_contains("No photo matches").is_none(),
            "{source}: no empty state while it waits"
        );
        // Past the delay, the count not in: the loader, named.
        now += 0.2;
        clock.set(now);
        h.settle();
        h.get_by_label(said);
        // The count in: the loader goes; ids come window by window.
        assert!(progress(&mut h, query, Some(1), 0), "{source}");
        h.settle();
        assert!(
            h.query_by_label(said).is_none(),
            "{source}: no loader once the count is in"
        );
        assert_eq!(waits(&h), Some((query, Some(1), 0)), "{source}");
        assert!(progress(&mut h, query, Some(1), 1), "{source}");
        assert_eq!(waits(&h), Some((query, Some(1), 1)), "{source}");
        // The older query's progress, come late: dropped.
        assert!(!progress(&mut h, older, Some(3), 3), "{source}");
        assert_eq!(waits(&h), Some((query, Some(1), 1)), "{source}");
        // Its answer: shown, the wait over; an older answer changes nothing.
        let shown = if folder == top {
            ["a.jpg", "b.jpg", "c.nef"].as_slice()
        } else {
            ["c.nef"].as_slice()
        };
        assert!(answer_late(&mut h, query, shown));
        assert!(!answer_late(&mut h, older, &["a.jpg"]));
        h.settle();
        assert_eq!(grid(&h), shown, "{source}");
        assert_eq!(waits(&h), None, "{source}");
        assert!(!progress(&mut h, query, Some(1), 1), "{source}: answered");
        // The bus said each progress with the node waited on.
        let events = h.state().app().handle().events_since(since);
        let said: Vec<&Value> = events
            .iter()
            .filter(|e| e.name == helios_gui::library_changed::PROGRESS)
            .map(|e| &e.data)
            .collect();
        assert_eq!(said.len(), 4, "{source}: {said:?}");
        assert_eq!(
            (
                &said[0]["query"],
                &said[0]["expected"],
                &said[0]["received"],
                &said[0]["waiting_on"],
                &said[0]["dropped"]
            ),
            (
                &json!(query),
                &json!(1),
                &json!(0),
                &waiting_on,
                &json!(false)
            ),
            "{source}"
        );
        assert_eq!(said[2]["dropped"], json!(true), "{source}: the older");
        assert_eq!(said[3]["dropped"], json!(true), "{source}: answered");
        h.state_mut().library_mut().set_folder(None);
        assert!(ask_slowly(&mut h).is_empty());
        h.settle();
    }

    // A folder on a node not reached: its symbol, never the loader.
    h.state_mut().library_mut().set_nodes(cloudy(false));
    h.state_mut()
        .library_mut()
        .set_folder(Some(&node("2024/raw")));
    let [(_, true)] = ask_slowly(&mut h)[..] else {
        panic!("one fresh query");
    };
    now += 1.0;
    clock.set(now);
    h.settle();
    h.get_by_label("On cloudy, offline");
    assert!(h.query_by_label("Waiting on cloudy").is_none());
    h.state_mut().library_mut().set_folder(None);
    assert!(ask_slowly(&mut h).is_empty());
    h.state_mut().library_mut().set_nodes(cloudy(true));

    // Through the host: the node's count said before the answer.
    let raw = root.join("raw").to_string_lossy().into_owned();
    let since = h.state().app().handle().last_event();
    h.state_mut().library_mut().set_folder(Some(&raw));
    settle(&mut h, &mut persist, 1.0);
    assert_eq!(grid(&h), ["c.nef"]);
    let events = h.state().app().handle().events_since(since);
    let fill = events
        .iter()
        .find(|e| e.name == helios_gui::library_changed::FILL)
        .expect("the fill said");
    let told = events
        .iter()
        .find(|e| {
            e.name == helios_gui::library_changed::PROGRESS && e.data["query"] == fill.data["query"]
        })
        .expect("its progress said");
    assert_eq!(told.data["expected"], json!(1));
    assert_eq!(told.data["waiting_on"], Value::Null);
    // The ids came with the progress, before the answer: every one of
    // them, for the grid's pending cells.
    let came: u64 = events
        .iter()
        .filter(|e| {
            e.name == helios_gui::library_changed::PROGRESS && e.data["query"] == fill.data["query"]
        })
        .filter_map(|e| e.data["came"].as_u64())
        .sum();
    assert_eq!(came, 1, "the folder's one photo came with its progress");
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The Library's Filters docked above its Results across the window: a
/// bar's shape, the search and the scope's chip on one line inside it.
/// The sources are the Explore panel's (the commander): a folder chosen
/// there scopes the grid, its chip in the bar.
#[test]
fn the_filters_docked_above_the_results_draw_one_line_with_the_sources_behind_a_drop_down() {
    use egui_pop::model::ids::PanelId;
    use egui_pop::model::layout::Node;
    use egui_pop::model::panels::Area;
    let root = temp("bar");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    // The sources in Explore, no drop-down in the Filters.
    h.get_by_label("Folders");
    assert!(h.query_by_label("Sources").is_none());

    let filters = PanelId::new("helios.filters").unwrap();
    let results = PanelId::new("helios.vault").unwrap();
    let mut layout = h.state().layout();
    layout.remove(&filters);
    layout.remove(&results);
    // Across the window's middle: the Filters above, the Results under
    // them beside what the middle held.
    let at = layout
        .areas
        .iter()
        .position(|(area, _)| *area == Area::Center);
    let below = match at.map(|at| layout.areas.remove(at).1) {
        Some(rest) => Node::Split {
            vertical: false,
            ratio: 0.6,
            a: Box::new(Node::tab(results)),
            b: Box::new(rest),
        },
        None => Node::tab(results),
    };
    layout.areas.push((
        Area::Center,
        Node::Split {
            vertical: true,
            ratio: 0.12,
            a: Box::new(Node::tab(filters)),
            b: Box::new(below),
        },
    ));
    h.state_mut().set_layout(layout);
    settle(&mut h, &mut persist, 1.0);

    let panel = h.state().target_rect("helios.filters").unwrap();
    assert!(
        panel.width() >= 2.0 * panel.height(),
        "docked as a bar: {panel:?}"
    );
    let search = h.get_by_label("Search images").rect();
    assert!(
        panel.contains_rect(search),
        "the search at {search:?} in {panel:?}"
    );
    assert!(h.query_by_label("Sources").is_none(), "no drop-down");

    // A folder chosen in Explore scopes the grid.
    h.get_by_label("Physical").click();
    settle(&mut h, &mut persist, 3.0);
    let raw = root.join("raw").to_string_lossy().into_owned();
    h.get_by_label("raw, 1").click();
    settle(&mut h, &mut persist, 5.0);
    assert_eq!(grid(&h), ["c.nef"]);
    assert_eq!(h.state().library().folder(), Some(raw));
    // The scope shows in the bar's line, removable there.
    let chip = h
        .query_all_by_label_contains("Folder: ")
        .next()
        .unwrap()
        .rect();
    assert!(
        chip.y_range().intersects(search.y_range()),
        "the restriction on the bar's line: {chip:?} {search:?}"
    );
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_folders_tree_starts_at_the_volumes_an_offline_one_greyed_and_browsable() {
    let root = temp("volumes");
    let card = root.join("card").join("DCIM");
    // The first two on the system disk, the third on a card not plugged in.
    let path = vault_with(&root, |n, name| {
        let (volume, dir, presence) = if n == 3 {
            ("uuid:card", card.clone(), Presence::Offline)
        } else {
            ("uuid:disk", root.join("photos"), Presence::Present)
        };
        Location {
            volume: Some(VolumeId(volume.into())),
            rel_path: Some(PathBuf::from(name)),
            presence,
            ..Location::seen(dir.join(name), 10, 1, 1)
        }
    });
    let (mut h, mut persist) = window(&root, &path);
    let seen = 1_700_000_000;
    let volume = |id: &str, name: &str, mount: Option<PathBuf>, at: u64| Volume {
        id: VolumeId(id.into()),
        identified_by: Identity::Uuid,
        name: name.into(),
        label: Some(name.into()),
        kind: VolumeKind::Removable,
        mount: mount.clone(),
        last_seen: Some(LastSeen {
            at,
            node: "here".into(),
            mount: mount.or_else(|| Some(card.clone())),
        }),
        ..Volume::remote("x", "y", name)
    };
    h.state_mut().library_mut().set_volumes(&[
        volume("uuid:card", "EOS_CARD", None, seen),
        // Mounted at the system's root: `/`, or the temporary folder's
        // drive (`C:\`) on Windows.
        volume(
            "uuid:disk",
            "System",
            root.ancestors().last().map(Path::to_path_buf),
            seen + 100,
        ),
    ]);
    h.get_by_label("Physical").click();
    settle(&mut h, &mut persist, 1.0);

    // Both volumes at the top, the one at hand first, with their counts.
    let volumes = h.state().library().folder_tree().unwrap();
    let tops: Vec<_> = volumes
        .iter()
        .map(|v| (v.name.as_str(), v.count, v.online))
        .collect();
    assert_eq!(tops, [("System", 2, true), ("EOS_CARD", 1, false)]);
    h.get_by_label("System, 2");
    // The offline one says so and when it was last seen.
    let day = helios_gui::library::day_text(seen as i64).unwrap();
    assert_eq!(volumes[1].last_seen, Some(seen));
    // Dimmed, said unavailable, its line saying when it was last seen.
    let said = |h: &Harness<'_, Shell>, label: &str| {
        h.get_by_label(label)
            .accesskit_node()
            .description()
            .unwrap_or_default()
    };
    assert_eq!(
        said(&h, "EOS_CARD, 1"),
        format!("Unavailable, Offline, last seen {day}")
    );
    assert_eq!(said(&h, "System, 2"), "", "a volume at hand is not dimmed");

    // Its folder still filters the grid: the photo is offline, its
    // thumbnail cached.
    let dcim = card.to_string_lossy().into_owned();
    assert_eq!(volumes[1].folders[0].path, dcim);
    let row = format!("{}, 1", volumes[1].folders[0].name);
    // Its folders dimmed too, still choosable. The row is named by its
    // whole path, wider than the side bar where the temporary folder's
    // path is long (Windows): chosen as assistive technology does, not at
    // its centre, which may lie past the bar.
    assert_eq!(
        said(&h, &row),
        format!("Unavailable, {dcim}"),
        "unavailable, then its tip: its whole path"
    );
    h.get_by_label(&row).click_accesskit();
    settle(&mut h, &mut persist, 5.0);
    {
        // The offline photo alone (named by its id: its file is not at hand).
        let library = h.state().library();
        let shown = library.shown();
        assert_eq!(shown.len(), 1, "{:?}", grid(&h));
        let entry = library.entry(&shown[0]).unwrap();
        assert_eq!(entry.presence, Presence::Offline);
    }
    assert_eq!(h.state().library().folder(), Some(dcim));
    h.get_by_label(&row).click_accesskit();
    settle(&mut h, &mut persist, 9.0);
    assert_eq!(grid(&h).len(), 3);

    // The offline folder's menu: nothing at hand, all greyed.
    row_menu(&mut h, &row);
    assert!(menu_greyed(&h).iter().all(|(_, greyed)| *greyed));
    // A volume at hand's: its mount point, shown, scanned, imported.
    row_menu(&mut h, "System, 2");
    assert!(menu_greyed(&h).iter().all(|(_, greyed)| !*greyed));
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The folder the workspace keeps, as written to its files.
fn kept_folder(config: &Path, workspace: &Path) -> Option<String> {
    Files::new(config, workspace)
        .load()
        .unwrap()
        .bundle
        .template
        .library
        .and_then(|l| l.folder)
}

/// A right click on a row of the folders tree: the shell's menu opens.
/// Near the row's start, as a user would: a row named by a long path
/// (the temporary folder's, on Windows) is wider than the side bar, and
/// its centre may lie past it.
fn row_menu(h: &mut Harness<'static, Shell>, row: &str) {
    let rect = h.get_by_label(row).rect();
    let pos = egui::pos2((rect.min.x + 40.0).min(rect.center().x), rect.center().y);
    h.hover_at(pos);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    for _ in 0..3 {
        h.settle();
    }
}

/// The folder menu's entries, each with whether it is greyed.
fn menu_greyed(h: &Harness<'_, Shell>) -> Vec<(&'static str, bool)> {
    [
        "Show in file manager",
        "Scan this folder",
        "Import new photos here",
    ]
    .into_iter()
    .map(|label| {
        // An entry's label ends with its command's keys, when it has some.
        let mut found = h.query_all_by_label_contains(label);
        let node = found
            .next()
            .unwrap_or_else(|| panic!("{label}: not in the menu"));
        assert!(found.next().is_none(), "{label}: twice");
        (label, node.accesskit_node().is_disabled())
    })
    .collect()
}

#[test]
fn the_folder_chosen_is_the_workspace_s_and_its_menu_imports_there() {
    let root = temp("folder-kept");
    let path = vault_file(&root);
    let (config, ws) = workspace(&root);
    let (mut h, mut persist) = open(&config, &ws, &path);
    let raw = root.join("raw").to_string_lossy().into_owned();
    h.get_by_label("Physical").click();
    settle(&mut h, &mut persist, 1.0);
    assert_eq!(kept_folder(&config, &ws), None);
    h.get_by_label("raw, 1").click();
    settle(&mut h, &mut persist, 5.0);
    assert_eq!(grid(&h), ["c.nef"]);
    assert_eq!(kept_folder(&config, &ws), Some(raw.clone()));

    // Another place of the window and back: the folder stays the focus's.
    for place in ["view.network", "view.library"] {
        h.state_mut().run(place, Value::Null, Origin::User).unwrap();
        settle(&mut h, &mut persist, 10.0);
    }
    assert_eq!(h.state().library().folder(), Some(raw.clone()));
    assert_eq!(grid(&h), ["c.nef"]);
    // Another library setting written: the folder stays, here and kept.
    h.state_mut()
        .run("library.sort", json!({ "by": "name" }), Origin::User)
        .unwrap();
    settle(&mut h, &mut persist, 15.0);
    assert_eq!(h.state().library().folder(), Some(raw.clone()));
    assert_eq!(kept_folder(&config, &ws), Some(raw.clone()));
    // A relative path changes nothing.
    h.state_mut()
        .run("library.folder", json!({ "path": "raw" }), Origin::User)
        .unwrap();
    settle(&mut h, &mut persist, 18.0);
    assert_eq!(h.state().library().folder(), Some(raw.clone()));
    assert_eq!(kept_folder(&config, &ws), Some(raw.clone()));
    drop((h, persist));

    // The workspace opened again: the same folder, the same grid.
    let (mut h, mut persist) = open(&config, &ws, &path);
    settle(&mut h, &mut persist, 20.0);
    assert_eq!(h.state().library().folder(), Some(raw.clone()));
    assert_eq!(grid(&h), ["c.nef"]);

    // The row's menu: its three commands, at hand.
    h.get_by_label("Physical").click();
    settle(&mut h, &mut persist, 25.0);
    row_menu(&mut h, "raw, 1");
    assert_eq!(
        menu_greyed(&h),
        [
            ("Show in file manager", false),
            ("Scan this folder", false),
            ("Import new photos here", false)
        ]
    );
    // "Import new photos here": the import window, on the folder.
    h.query_all_by_label_contains("Import new photos here")
        .next()
        .unwrap()
        .click();
    h.run_steps(4);
    assert!(h.state().import_window_open());
    assert_eq!(h.state().import_ticked(), [PathBuf::from(&raw)]);
    // The main window's folder is untouched by the import focus.
    assert_eq!(h.state().library().folder(), Some(raw.clone()));
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The collection the workspace keeps, as written to its files.
fn kept_collection(config: &Path, workspace: &Path) -> Option<String> {
    Files::new(config, workspace)
        .load()
        .unwrap()
        .bundle
        .template
        .library
        .and_then(|l| l.collection)
}

/// Runs a command as the user; the shell queues it for its frame.
fn run(h: &mut Harness<'static, Shell>, id: &str, args: Value) {
    h.state_mut().run(id, args, Origin::User).unwrap();
}

/// The albums as the Library shows them: name and count.
fn albums(h: &Harness<'_, Shell>) -> Vec<(String, usize)> {
    let library = h.state().library();
    library
        .albums()
        .unwrap_or_default()
        .iter()
        .map(|a| (a.name.clone(), library.album_count(a)))
        .collect()
}

#[test]
fn an_album_made_from_the_selection_scopes_the_grid_and_each_change_undoes() {
    let root = temp("albums");
    let path = vault_file(&root);
    let (config, ws) = workspace(&root);
    let (mut h, mut persist) = open(&config, &ws, &path);
    // As the desktop wires it: undo and redo move the vault's rows.
    let history = h.state().library_history();
    {
        let vault = persist.vault().clone();
        history.set_apply(Arc::new(move |changes, forward| {
            if forward {
                vault.replay(changes)
            } else {
                vault.revert(changes)
            }
        }));
    }
    h.get_by_label("Albums").click();
    settle(&mut h, &mut persist, 1.0);
    h.get_by_label("No album yet");

    // "New album…" from the selection: the form asks its name.
    h.state_mut()
        .library_mut()
        .select_ids(&[id(1).hex(), id(3).hex()]);
    h.get_by_label("New album…").click();
    settle(&mut h, &mut persist, 2.0);
    run(
        &mut h,
        "dialog.answer",
        json!({ "values": { "name": "Trip 2024" } }),
    );
    settle(&mut h, &mut persist, 3.0);
    assert_eq!(albums(&h), [("Trip 2024".to_string(), 2)]);
    let line = history.line();
    assert_eq!(
        line.undo.last().unwrap().label.text,
        "New album “Trip 2024”"
    );

    // A click scopes the grid to it, kept with the workspace.
    h.get_by_label("Trip 2024, 2").click();
    settle(&mut h, &mut persist, 5.0);
    assert_eq!(grid(&h), ["a.jpg", "c.nef"]);
    assert_eq!(
        h.state().library().collection().as_deref(),
        Some("trip-2024")
    );
    assert_eq!(kept_collection(&config, &ws).as_deref(), Some("trip-2024"));

    // Photos added and removed by an agent: the grid follows.
    run(
        &mut h,
        "library.collection.add",
        json!({ "id": "trip-2024", "images": [id(2).hex()] }),
    );
    settle(&mut h, &mut persist, 8.0);
    assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"]);
    run(
        &mut h,
        "library.collection.remove",
        json!({ "id": "trip-2024", "images": [id(1).hex()] }),
    );
    settle(&mut h, &mut persist, 11.0);
    assert_eq!(grid(&h), ["b.jpg", "c.nef"]);
    assert_eq!(
        history.line().undo.last().unwrap().label.text,
        "Remove 1 photos from “Trip 2024”"
    );
    // Undone: the photo is back in the album and the grid.
    let undone = history.undo(
        &egui_pop::api::history::Request::new(helios_gui::library_history::LIBRARY),
        &egui_pop::model::commands::Origin::User,
    );
    assert!(
        matches!(undone, egui_pop::api::history::Answer::Done(Ok(_))),
        "{undone:?}"
    );
    settle(&mut h, &mut persist, 14.0);
    assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"]);
    assert_eq!(albums(&h), [("Trip 2024".to_string(), 3)]);

    // Renamed; a name taken or an unknown album refused.
    run(
        &mut h,
        "library.collection.rename",
        json!({ "id": "trip-2024", "name": "Summer" }),
    );
    settle(&mut h, &mut persist, 17.0);
    assert_eq!(albums(&h), [("Summer".to_string(), 3)]);
    run(
        &mut h,
        "library.collection.create",
        json!({ "name": "SUMMER" }),
    );
    run(&mut h, "library.collection", json!({ "id": "nope" }));
    settle(&mut h, &mut persist, 20.0);
    assert_eq!(albums(&h).len(), 1);
    assert_eq!(
        h.state().library().collection().as_deref(),
        Some("trip-2024")
    );
    drop((h, persist));

    // The workspace opened again: the same album, the same grid.
    let (mut h, mut persist) = open(&config, &ws, &path);
    settle(&mut h, &mut persist, 22.0);
    assert_eq!(
        h.state().library().collection().as_deref(),
        Some("trip-2024")
    );
    assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"]);

    // Deleted: an album that is not there shows no photo; the photos stay
    // in the Library.
    run(
        &mut h,
        "library.collection.delete",
        json!({ "id": "trip-2024" }),
    );
    settle(&mut h, &mut persist, 25.0);
    assert!(albums(&h).is_empty());
    assert!(grid(&h).is_empty());
    run(&mut h, "library.collection", json!({ "id": null }));
    settle(&mut h, &mut persist, 28.0);
    assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"]);
    assert_eq!(kept_collection(&config, &ws), None);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The warnings the shell gave so far, as one text.
fn warnings(h: &Harness<'_, Shell>) -> String {
    h.state()
        .notices()
        .iter()
        .map(|n| n.text.clone())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn a_smart_album_made_through_its_form_scopes_the_grid_and_its_rules_undo() {
    let root = temp("smart");
    let path = vault_file(&root);
    let (config, ws) = workspace(&root);
    let (mut h, mut persist) = open(&config, &ws, &path);
    let history = h.state().library_history();
    {
        let vault = persist.vault().clone();
        history.set_apply(Arc::new(move |changes, forward| {
            if forward {
                vault.replay(changes)
            } else {
                vault.revert(changes)
            }
        }));
    }
    h.get_by_label("Albums").click();
    settle(&mut h, &mut persist, 1.0);

    // "New smart album…": the form asks its name and its conditions.
    h.get_by_label("New smart album…").click();
    settle(&mut h, &mut persist, 2.0);
    run(
        &mut h,
        "dialog.answer",
        json!({ "values": { "name": "Best", "rating": 3 } }),
    );
    settle(&mut h, &mut persist, 3.0);
    assert_eq!(albums(&h), [("Best".to_string(), 1)]);
    assert_eq!(
        history.line().undo.last().unwrap().label.text,
        "New smart album “Best”"
    );

    // A click on it (marked as smart) scopes the grid, as an album's.
    h.get_by_label("⚙ Best, 1").click();
    settle(&mut h, &mut persist, 5.0);
    assert_eq!(h.state().library().collection().as_deref(), Some("best"));
    assert_eq!(kept_collection(&config, &ws).as_deref(), Some("best"));
    assert_eq!(grid(&h), ["a.jpg"]);

    // An agent sets nested rules: the grid and the count follow.
    run(
        &mut h,
        "library.collection.rules",
        json!({ "id": "best", "rules": {"match": "any", "rules": [
            {"match": "all", "rules": [
                {"field": "camera", "op": "is", "value": "Z 8"},
                {"field": "rating", "op": "<=", "value": 1},
            ]},
            {"field": "file_type", "op": "is", "value": "nef"},
        ]} }),
    );
    settle(&mut h, &mut persist, 8.0);
    assert_eq!(grid(&h), ["b.jpg", "c.nef"]);
    assert_eq!(albums(&h), [("Best".to_string(), 2)]);
    assert_eq!(
        history.line().undo.last().unwrap().label.text,
        "Edit the rules of “Best”"
    );

    // Refused with their reason: an unknown field, photos put in a smart
    // album.
    run(
        &mut h,
        "library.collection.rules",
        json!({ "id": "best", "rules": {"match": "all", "rules": [
            {"field": "colour", "op": "is", "value": "red"},
        ]} }),
    );
    run(
        &mut h,
        "library.collection.add",
        json!({ "id": "best", "images": [id(1).hex()] }),
    );
    settle(&mut h, &mut persist, 11.0);
    let said = warnings(&h);
    assert!(said.contains("unknown field `colour`"), "{said}");
    assert!(said.contains("smart album"), "{said}");
    assert_eq!(grid(&h), ["b.jpg", "c.nef"]);

    // Undone: the first rules again.
    let undone = history.undo(
        &egui_pop::api::history::Request::new(helios_gui::library_history::LIBRARY),
        &egui_pop::model::commands::Origin::User,
    );
    assert!(
        matches!(undone, egui_pop::api::history::Answer::Done(Ok(_))),
        "{undone:?}"
    );
    settle(&mut h, &mut persist, 14.0);
    assert_eq!(grid(&h), ["a.jpg"]);
    assert_eq!(albums(&h), [("Best".to_string(), 1)]);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The open rule editor's state, as `library.collection.rules.edit`
/// answers it (`Value::Null` when closed).
fn editor(h: &Harness<'_, Shell>) -> Value {
    h.state()
        .rule_editor()
        .map_or(Value::Null, helios_gui::rule_editor::RuleEditor::state)
}

/// The rule editor's picture on a nested tree that shows each kind of
/// value box (a number between two bounds, a relative date with its
/// unit, a colour label picked from a list, a typed text) and a fault
/// under its condition. Regenerated by the box's `gui-snapshots` job with
/// `test=library_filter`.
#[test]
fn rule_editor_snapshots() {
    use crate::shot::Shots as _;

    let root = temp("rule-shots");
    let path = vault_file(&root);
    let (config, ws) = workspace(&root);
    let (mut h, mut persist) = open(&config, &ws, &path);
    h.get_by_label("Albums").click();
    settle(&mut h, &mut persist, 1.0);
    run(
        &mut h,
        "library.collection.create",
        json!({ "name": "Best", "kind": "smart", "rules": {"match": "any", "rules": [
            {"field": "rating", "op": "between", "value": [2, 4]},
            {"match": "all", "rules": [
                {"field": "captured", "op": "within", "value": {"last": 2, "unit": "weeks"}},
                {"field": "label", "op": "has", "value": "red"},
            ]},
            {"field": "camera", "op": "is", "value": "Z 8"},
            {"field": "rating", "op": ">=", "value": 3},
        ]} }),
    );
    settle(&mut h, &mut persist, 2.0);
    run(&mut h, "library.collection.rules", json!({ "id": "best" }));
    settle(&mut h, &mut persist, 3.0);
    // A fault said under its condition.
    run(
        &mut h,
        "library.collection.rules.edit",
        json!({ "edit": "value", "at": [3], "value": "9" }),
    );
    settle(&mut h, &mut persist, 4.0);
    assert_eq!(editor(&h)["faults"][0]["at"], json!([3]));
    let mut results = egui_kittest::SnapshotResults::new();
    let rect = h
        .state()
        .target_rect(helios_gui::rule_editor_ui::RECT)
        .unwrap();
    results.add(h.try_shot_of("rule-editor-pop-dark-1x", rect));
    drop(results);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_nested_tree_is_built_in_the_rule_editor_each_edit_undone() {
    let root = temp("rule-editor");
    let path = vault_file(&root);
    let (config, ws) = workspace(&root);
    let (mut h, mut persist) = open(&config, &ws, &path);
    let history = h.state().library_history();
    {
        let vault = persist.vault().clone();
        history.set_apply(Arc::new(move |changes, forward| {
            if forward {
                vault.replay(changes)
            } else {
                vault.revert(changes)
            }
        }));
    }
    h.get_by_label("Albums").click();
    settle(&mut h, &mut persist, 1.0);
    run(
        &mut h,
        "library.collection.create",
        json!({ "name": "Best", "kind": "smart", "rules": {"match": "all", "rules": [
            {"field": "rating", "op": ">=", "value": 3},
        ]} }),
    );
    settle(&mut h, &mut persist, 2.0);
    run(&mut h, "library.collection", json!({ "id": "best" }));
    settle(&mut h, &mut persist, 3.0);
    assert_eq!(grid(&h), ["a.jpg"]);

    // "Edit the rules…" opens the editor on the tree; its own button adds
    // a condition.
    run(&mut h, "library.collection.rules", json!({ "id": "best" }));
    settle(&mut h, &mut persist, 4.0);
    assert_eq!(editor(&h)["id"], "best");
    h.get_by_label("+ Condition").click();
    settle(&mut h, &mut persist, 5.0);
    assert_eq!(editor(&h)["draft"]["rules"].as_array().unwrap().len(), 2);
    let edit = "library.collection.rules.edit";
    run(&mut h, edit, json!({ "edit": "undo" }));
    settle(&mut h, &mut persist, 6.0);
    assert_eq!(editor(&h)["draft"]["rules"].as_array().unwrap().len(), 1);
    run(&mut h, edit, json!({ "edit": "redo" }));
    settle(&mut h, &mut persist, 7.0);
    assert_eq!(editor(&h)["draft"]["rules"].as_array().unwrap().len(), 2);

    // An invalid value: its reason under it, and the rules not applied.
    run(
        &mut h,
        edit,
        json!({ "edit": "value", "at": [1], "value": "9" }),
    );
    settle(&mut h, &mut persist, 8.0);
    assert_eq!(editor(&h)["faults"][0]["at"], json!([1]));
    assert!(h.query_by_label_contains("not in [0, 5]").is_some());
    run(&mut h, edit, json!({ "edit": "apply" }));
    settle(&mut h, &mut persist, 9.0);
    let said = warnings(&h);
    assert!(
        said.contains("rules[1]") && said.contains("not in [0, 5]"),
        "{said}"
    );
    assert!(!editor(&h).is_null(), "still open");
    assert_eq!(grid(&h), ["a.jpg"]);

    // A nested tree, edit by edit.
    for args in [
        json!({ "edit": "remove", "at": [1] }),
        json!({ "edit": "remove", "at": [0] }),
        json!({ "edit": "match", "at": [], "match": "any" }),
        json!({ "edit": "add_group", "at": [] }),
        json!({ "edit": "add_condition", "at": [0] }),
        json!({ "edit": "field", "at": [0, 0], "field": "camera" }),
        json!({ "edit": "value", "at": [0, 0], "value": "Z 8" }),
        json!({ "edit": "add_condition", "at": [0] }),
        json!({ "edit": "op", "at": [0, 1], "op": "<=" }),
        json!({ "edit": "value", "at": [0, 1], "value": "1" }),
        json!({ "edit": "add_condition", "at": [] }),
        json!({ "edit": "field", "at": [1], "field": "file_type" }),
        json!({ "edit": "value", "at": [1], "value": "nef" }),
        json!({ "edit": "move", "at": [1], "to": 0 }),
    ] {
        run(&mut h, edit, args);
        h.settle();
    }
    settle(&mut h, &mut persist, 10.0);
    let expected = json!({"match": "any", "rules": [
        {"field": "file_type", "op": "is", "value": "nef"},
        {"match": "all", "rules": [
            {"field": "camera", "op": "is", "value": "Z 8"},
            {"field": "rating", "op": "<=", "value": 1},
        ]},
    ]});
    assert_eq!(editor(&h)["rules"], expected);
    run(&mut h, edit, json!({ "edit": "undo" }));
    settle(&mut h, &mut persist, 11.0);
    assert_eq!(
        editor(&h)["rules"]["rules"][0]["match"],
        "all",
        "the move undone"
    );
    run(&mut h, edit, json!({ "edit": "redo" }));
    settle(&mut h, &mut persist, 12.0);
    assert_eq!(editor(&h)["rules"], expected);
    run(&mut h, edit, json!({ "edit": "apply" }));
    settle(&mut h, &mut persist, 13.0);
    settle(&mut h, &mut persist, 14.0);
    assert!(editor(&h).is_null(), "the editor closed");
    assert!(h.query_by_label("+ Condition").is_none());
    assert_eq!(grid(&h), ["b.jpg", "c.nef"]);
    assert_eq!(albums(&h), [("Best".to_string(), 2)]);
    assert_eq!(
        history.line().undo.last().unwrap().label.text,
        "Edit the rules of “Best”"
    );

    // The whole edit is one step of the library's history.
    let undone = history.undo(
        &egui_pop::api::history::Request::new(helios_gui::library_history::LIBRARY),
        &egui_pop::model::commands::Origin::User,
    );
    assert!(
        matches!(undone, egui_pop::api::history::Answer::Done(Ok(_))),
        "{undone:?}"
    );
    settle(&mut h, &mut persist, 16.0);
    assert_eq!(grid(&h), ["a.jpg"]);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The first quick collection's row in the Albums section, the target
/// ("+"), by its count.
fn quick_row(count: usize) -> String {
    format!("⚡ Quick collection, + {count}")
}

/// The steps of the library's history, newest last.
fn steps(h: &Harness<'_, Shell>) -> Vec<String> {
    h.state()
        .library_history()
        .line()
        .undo
        .iter()
        .map(|s| s.label.text.clone())
        .collect()
}

#[test]
fn b_toggles_the_quick_collection_which_scopes_the_grid_and_saves_as_an_album() {
    let root = temp("quick");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    let history = h.state().library_history();
    {
        let vault = persist.vault().clone();
        history.set_apply(Arc::new(move |changes, forward| {
            if forward {
                vault.replay(changes)
            } else {
                vault.revert(changes)
            }
        }));
    }
    h.get_by_label("Albums").click();
    settle(&mut h, &mut persist, 1.0);
    // Always there, pinned first, even with no album.
    h.get_by_label(&quick_row(0));
    h.get_by_label("No album yet");

    // B in the grid: the selection goes in, one step; the badge shows.
    h.state_mut()
        .library_mut()
        .select_ids(&[id(1).hex(), id(3).hex()]);
    run(&mut h, "helios.vault.focus", json!(null));
    h.settle();
    let before = steps(&h).len();
    h.key_press(Key::B);
    settle(&mut h, &mut persist, 2.0);
    assert_eq!(h.state().library().quick_count(), 2);
    h.get_by_label(&quick_row(2));
    let s = steps(&h);
    assert_eq!(s.len(), before + 1);
    assert_eq!(s.last().unwrap(), "Add 2 photos to the quick collection");
    let badges = |h: &Harness<'_, Shell>, n: u8| {
        h.state()
            .library()
            .badges_of(&h.ctx, &id(n).hex())
            .contains(&"quick".to_string())
    };
    assert!(badges(&h, 1) && badges(&h, 3) && !badges(&h, 2));

    // B again: out, one more step; undone, back in.
    h.key_press(Key::B);
    settle(&mut h, &mut persist, 5.0);
    assert_eq!(h.state().library().quick_count(), 0);
    assert!(!badges(&h, 1));
    let s = steps(&h);
    assert_eq!(s.len(), before + 2);
    assert_eq!(
        s.last().unwrap(),
        "Remove 2 photos from the quick collection"
    );
    let undone = history.undo(
        &egui_pop::api::history::Request::new(helios_gui::library_history::LIBRARY),
        &egui_pop::model::commands::Origin::User,
    );
    assert!(
        matches!(undone, egui_pop::api::history::Answer::Done(Ok(_))),
        "{undone:?}"
    );
    settle(&mut h, &mut persist, 8.0);
    assert_eq!(h.state().library().quick_count(), 2);
    assert!(badges(&h, 3));

    // B typed in a text field does not toggle.
    h.get_by_label("Search images").click();
    h.settle();
    h.key_press(Key::B);
    settle(&mut h, &mut persist, 10.0);
    assert_eq!(h.state().library().quick_count(), 2);
    assert_eq!(steps(&h).len(), before + 1);

    // A click on its row scopes the grid: `collection:quick`.
    h.get_by_label(&quick_row(2)).click();
    settle(&mut h, &mut persist, 12.0);
    assert_eq!(h.state().library().collection().as_deref(), Some("quick"));
    assert_eq!(grid(&h), ["a.jpg", "c.nef"]);
    filter(&mut h, &mut persist, "collection:quick camera:R5");
    assert_eq!(grid(&h), ["c.nef"]);
    filter(&mut h, &mut persist, "collection:quick");
    assert_eq!(grid(&h), ["a.jpg", "c.nef"]);

    // Saved as an album, kept: its photos stay in the quick collection.
    run(&mut h, "library.quick.saveAs", json!({ "name": "Picks" }));
    settle(&mut h, &mut persist, 16.0);
    assert_eq!(albums(&h), [("Picks".to_string(), 2)]);
    assert_eq!(h.state().library().quick_count(), 2);
    assert_eq!(
        steps(&h).last().unwrap(),
        "Save the quick collection as “Picks”"
    );
    // Through its form, emptied: the grid scoped to it shows none.
    run(&mut h, "library.quick.saveAs", json!({}));
    settle(&mut h, &mut persist, 18.0);
    run(
        &mut h,
        "dialog.answer",
        json!({ "values": { "name": "Best", "clear": true } }),
    );
    settle(&mut h, &mut persist, 20.0);
    assert_eq!(
        albums(&h),
        [("Best".to_string(), 2), ("Picks".to_string(), 2)]
    );
    assert_eq!(h.state().library().quick_count(), 0);
    assert!(grid(&h).is_empty());
    // Empty: nothing to save.
    run(&mut h, "library.quick.saveAs", json!({ "name": "Again" }));
    settle(&mut h, &mut persist, 21.0);
    let said = warnings(&h);
    assert!(said.contains("the quick collection is empty"), "{said}");
    assert_eq!(albums(&h).len(), 2);

    // An agent fills it by ids, then clears it, one step each.
    run(
        &mut h,
        "library.quick.toggle",
        json!({ "images": [id(2).hex()] }),
    );
    settle(&mut h, &mut persist, 22.0);
    assert_eq!(grid(&h), ["b.jpg"]);
    assert_eq!(h.state().library().quick_count(), 1);
    run(&mut h, "library.quick.clear", json!({}));
    settle(&mut h, &mut persist, 24.0);
    assert_eq!(h.state().library().quick_count(), 0);
    assert_eq!(steps(&h).last().unwrap(), "Clear the quick collection");
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// Named quick collections with a target: an agent makes,
/// renames, targets and deletes them through `library.quick.*`; B puts
/// the selection in the target; photos dropped on a named one's row go
/// in; each change is one step of the library's history, undone.
#[test]
fn named_quick_collections_take_b_and_drops_through_the_target_each_step_undone() {
    use helios_gui::library::DropOn;
    let root = temp("quicks");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    let history = h.state().library_history();
    {
        let vault = persist.vault().clone();
        history.set_apply(Arc::new(move |changes, forward| {
            if forward {
                vault.replay(changes)
            } else {
                vault.revert(changes)
            }
        }));
    }
    let undo = |history: &helios_gui::library_history::LibraryHistory| {
        let undone = history.undo(
            &egui_pop::api::history::Request::new(helios_gui::library_history::LIBRARY),
            &egui_pop::model::commands::Origin::User,
        );
        assert!(
            matches!(undone, egui_pop::api::history::Answer::Done(Ok(_))),
            "{undone:?}"
        );
    };
    // An agent's command: queued for the shell's frame, its answer read
    // from the history.
    let agent = |h: &mut Harness<'static, Shell>, id: &str, args: Value| {
        let out = h
            .state_mut()
            .run(id, args, Origin::Agent("mcp".into()))
            .unwrap();
        if out != json!({ "queued": true }) {
            return out;
        }
        h.settle();
        h.state()
            .history()
            .into_iter()
            .rev()
            .find(|r| r.id == id)
            .unwrap_or_else(|| panic!("{id} never ran"))
            .result
            .unwrap()
    };
    h.get_by_label("Albums").click();
    settle(&mut h, &mut persist, 1.0);
    h.get_by_label(&quick_row(0));

    // An agent makes two, one the target at once.
    let made = agent(
        &mut h,
        "library.quick.create",
        json!({ "name": "Picks", "images": [id(1).hex()] }),
    );
    assert_eq!(made["id"], "picks", "{made}");
    agent(
        &mut h,
        "library.quick.create",
        json!({ "name": "Maybe", "target": true }),
    );
    settle(&mut h, &mut persist, 2.0);
    let listed = agent(&mut h, "library.quick.list", json!({}));
    let rows: Vec<(String, u64, bool)> = listed["quick"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| {
            (
                q["id"].as_str().unwrap().to_string(),
                q["count"].as_u64().unwrap(),
                q["target"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("quick".to_string(), 0, false),
            ("maybe".to_string(), 0, true),
            ("picks".to_string(), 1, false),
        ],
        "{listed}"
    );
    h.get_by_label("⚡ Quick collection, 0");
    h.get_by_label("⚡ Maybe, + 0");
    h.get_by_label("⚡ Picks, 1");
    assert!(answer_err(
        &mut h,
        "library.quick.create",
        json!({ "name": "picks" })
    ));

    // B: the selection goes in the target, not the first one; one step.
    h.state_mut()
        .library_mut()
        .select_ids(&[id(2).hex(), id(3).hex()]);
    run(&mut h, "helios.vault.focus", json!(null));
    h.settle();
    h.key_press(Key::B);
    settle(&mut h, &mut persist, 3.0);
    h.get_by_label("⚡ Maybe, + 2");
    h.get_by_label("⚡ Quick collection, 0");
    assert_eq!(
        steps(&h).last().unwrap(),
        "Add 2 photos to the quick collection “Maybe”"
    );

    // The selection dropped on a named quick collection (not the target)
    // goes in.
    let (from, to) = (
        cell_at(&h, "c.nef"),
        h.get_by_label("⚡ Picks, 1").rect().center(),
    );
    drag_onto(&mut h, from, to, |h| {
        assert_eq!(
            h.state().library().drop_hover(),
            Some((DropOn::Quick("picks".into()), true))
        );
    });
    settle(&mut h, &mut persist, 4.0);
    h.get_by_label("⚡ Picks, 3");
    assert_eq!(
        steps(&h).last().unwrap(),
        "Add 2 photos to the quick collection “Picks”"
    );
    undo(&history);
    settle(&mut h, &mut persist, 5.0);
    h.get_by_label("⚡ Picks, 1");

    // Renamed, targeted back to the first, removed from: one step each.
    agent(
        &mut h,
        "library.quick.rename",
        json!({ "id": "picks", "name": "Keepers" }),
    );
    settle(&mut h, &mut persist, 6.0);
    h.get_by_label("⚡ Keepers, 1");
    agent(&mut h, "library.quick.target", json!({ "id": "quick" }));
    settle(&mut h, &mut persist, 7.0);
    h.get_by_label(&quick_row(0));
    h.get_by_label("⚡ Maybe, 2");
    run(
        &mut h,
        "library.quick.remove",
        json!({ "id": "maybe", "images": [id(2).hex()] }),
    );
    settle(&mut h, &mut persist, 8.0);
    h.get_by_label("⚡ Maybe, 1");
    undo(&history);
    settle(&mut h, &mut persist, 9.0);
    h.get_by_label("⚡ Maybe, 2");

    // The target deleted: the first one is the target again; undone, it
    // comes back as the target with its photos.
    run(&mut h, "library.quick.target", json!({ "id": "maybe" }));
    settle(&mut h, &mut persist, 10.0);
    assert!(answer_err(
        &mut h,
        "library.quick.delete",
        json!({ "id": "quick" })
    ));
    run(&mut h, "library.quick.delete", json!({ "id": "maybe" }));
    settle(&mut h, &mut persist, 11.0);
    assert!(h.query_by_label("⚡ Maybe, + 2").is_none());
    h.get_by_label(&quick_row(0));
    assert_eq!(
        steps(&h).last().unwrap(),
        "Delete the quick collection “Maybe”"
    );
    undo(&history);
    settle(&mut h, &mut persist, 12.0);
    h.get_by_label("⚡ Maybe, + 2");
    assert_eq!(h.state().library().quick_target(), "maybe");

    // A click on a named one scopes the grid to it.
    h.get_by_label("⚡ Maybe, + 2").click();
    settle(&mut h, &mut persist, 13.0);
    assert_eq!(h.state().library().collection().as_deref(), Some("maybe"));
    assert_eq!(grid(&h), ["b.jpg", "c.nef"]);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// A command's answer, run as the user (the shell's queued for its
/// frame, then read from its history).
fn answer(h: &mut Harness<'static, Shell>, id: &str, args: Value) -> Value {
    let out = h.state_mut().run(id, args, Origin::User).unwrap();
    if out != json!({ "queued": true }) {
        return out;
    }
    h.settle();
    h.state()
        .history()
        .into_iter()
        .rev()
        .find(|r| r.id == id)
        .unwrap_or_else(|| panic!("{id} never ran"))
        .result
        .unwrap()
}

/// The queries of a list `library.filter.recent` answers.
fn queries(list: &Value, kind: &str) -> Vec<String> {
    list[kind]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["query"].as_str().unwrap().to_string())
        .collect()
}

/// The dialog open in the main window, if any.
fn main_dialog(h: &Harness<'_, Shell>) -> Option<String> {
    h.state()
        .app()
        .handle()
        .service(&egui_pop::api::dialogs::DIALOGS)
        .unwrap()
        .current_in(egui::ViewportId::ROOT)
        .map(|(_, d)| d.title().to_string())
}

#[test]
fn filters_used_are_recent_pinned_kept_and_applied_from_ctrl_shift_k() {
    let root = temp("recent");
    let path = vault_file(&root);
    let (config, ws) = workspace(&root);
    let (mut h, mut persist) = open(&config, &ws, &path);
    settle(&mut h, &mut persist, 1.0);

    // Applied by an agent: each first of the recent ones, once.
    for (at, q) in [(2.0, "camera:R5"), (3.0, "rating>=1"), (4.0, "camera:R5")] {
        run(&mut h, "library.filter.apply", json!({ "query": q }));
        settle(&mut h, &mut persist, at);
    }
    assert_eq!(grid(&h), ["c.nef"]);
    // The search field set by code is not a filter used.
    filter(&mut h, &mut persist, "label:red");
    let list = answer(&mut h, "library.filter.recent", json!({}));
    assert_eq!(queries(&list, "recent"), ["camera:R5", "rating>=1"]);
    assert_eq!(list["in_force"], json!("label:red"));

    // Pinned: out of the recent ones, listed first.
    run(
        &mut h,
        "library.filter.pin",
        json!({ "query": "rating>=1" }),
    );
    settle(&mut h, &mut persist, 5.0);
    let list = answer(&mut h, "library.filter.recent", json!({}));
    assert_eq!(queries(&list, "pinned"), ["rating>=1"]);
    assert_eq!(queries(&list, "recent"), ["camera:R5"]);

    // Ctrl+Shift+K in the grid: the switcher, in this window; the
    // pinned filter chosen by its words applies to the grid.
    run(&mut h, "helios.vault.focus", json!(null));
    h.settle();
    h.key_press_modifiers(egui::Modifiers::CTRL | egui::Modifiers::SHIFT, Key::K);
    h.settle();
    h.settle();
    assert_eq!(main_dialog(&h).as_deref(), Some("Recent filters"));
    let current = answer(&mut h, "dialog.current", json!(null));
    let shown = current.to_string();
    assert!(
        shown.contains("rating>=1") && shown.contains("camera:R5") && shown.contains("pinned"),
        "{shown}"
    );
    h.input_mut()
        .events
        .push(egui::Event::Text("rating".into()));
    h.settle();
    h.key_press(Key::Enter);
    settle(&mut h, &mut persist, 6.0);
    assert_eq!(main_dialog(&h), None);
    assert_eq!(grid(&h), ["a.jpg", "b.jpg"]);

    // Typed in a text field, Ctrl+Shift+K does not open it.
    h.get_by_label("Search images").click();
    h.settle();
    h.key_press_modifiers(egui::Modifiers::CTRL | egui::Modifiers::SHIFT, Key::K);
    h.settle();
    h.settle();
    assert_eq!(main_dialog(&h), None);

    // Unpinned and pinned again; kept across a restart, in the vault.
    run(
        &mut h,
        "library.filter.pin",
        json!({ "query": "camera:R5", "pinned": true }),
    );
    settle(&mut h, &mut persist, 7.0);
    drop((h, persist));
    let (mut h, mut persist) = open(&config, &ws, &path);
    settle(&mut h, &mut persist, 1.0);
    let list = answer(&mut h, "library.filter.recent", json!({}));
    assert_eq!(queries(&list, "pinned"), ["rating>=1", "camera:R5"]);
    assert!(queries(&list, "recent").is_empty(), "{list}");
    run(
        &mut h,
        "library.filter.pin",
        json!({ "query": "rating>=1", "pinned": false }),
    );
    settle(&mut h, &mut persist, 2.0);
    let list = answer(&mut h, "library.filter.recent", json!({}));
    assert_eq!(queries(&list, "recent"), ["rating>=1"]);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// Album sets (`docs/design/library.md`, L6): nested sets show as groups
/// that open and close, each with the count of its albums' photos
/// together; a click scopes the grid to that union; moves in and out
/// undo; a set never goes inside itself (refused with the reason);
/// deleting a set keeps its albums, moved up.
#[test]
fn album_sets_nest_count_the_union_and_move_with_undo() {
    let root = temp("sets");
    let path = vault_file(&root);
    let (config, ws) = workspace(&root);
    let (mut h, mut persist) = open(&config, &ws, &path);
    let history = h.state().library_history();
    {
        let vault = persist.vault().clone();
        history.set_apply(Arc::new(move |changes, forward| {
            if forward {
                vault.replay(changes)
            } else {
                vault.revert(changes)
            }
        }));
    }
    let undo = |h: &mut Harness<'static, Shell>, persist: &mut Persist<SqliteStore>, at: f64| {
        let undone = history.undo(
            &egui_pop::api::history::Request::new(helios_gui::library_history::LIBRARY),
            &egui_pop::model::commands::Origin::User,
        );
        assert!(
            matches!(undone, egui_pop::api::history::Answer::Done(Ok(_))),
            "{undone:?}"
        );
        settle(h, persist, at);
    };
    h.get_by_label("Albums").click();
    settle(&mut h, &mut persist, 1.0);
    let ids = |n: &[u8]| n.iter().map(|&n| id(n).hex()).collect::<Vec<_>>();
    run(
        &mut h,
        "library.collection.create",
        json!({ "name": "Trip", "images": ids(&[1, 2]) }),
    );
    run(
        &mut h,
        "library.collection.create",
        json!({ "name": "Home", "images": ids(&[2, 3]) }),
    );
    run(
        &mut h,
        "library.collection.create",
        json!({ "kind": "set", "name": "Travel" }),
    );
    settle(&mut h, &mut persist, 2.0);
    run(
        &mut h,
        "library.collection.create",
        json!({ "kind": "set", "name": "Inner", "set": "travel" }),
    );
    settle(&mut h, &mut persist, 3.0);
    assert_eq!(
        history.line().undo.last().unwrap().label.text,
        "New album set “Inner”"
    );
    // Moved into the nested set: both sets count the album's photos.
    run(
        &mut h,
        "library.collection.move",
        json!({ "id": "trip", "set": "inner" }),
    );
    settle(&mut h, &mut persist, 4.0);
    assert_eq!(
        history.line().undo.last().unwrap().label.text,
        "Move “Trip” into a set"
    );
    // A set holding one member is one row with it, as Visual Studio
    // Code's explorer compacts a folder chain: the album's count.
    h.get_by_label("Travel / Inner / Trip, 2");
    assert!(h.query_by_label("Show or hide Travel").is_none());
    // A second album in the outer set: its count is the union, and it is
    // a row of its own again.
    run(
        &mut h,
        "library.collection.move",
        json!({ "id": "home", "set": "travel" }),
    );
    settle(&mut h, &mut persist, 5.0);
    h.get_by_label("Travel, 3");
    h.get_by_label("Inner / Trip, 2");
    h.get_by_label("Travel, 3").click();
    settle(&mut h, &mut persist, 6.0);
    assert_eq!(h.state().library().collection().as_deref(), Some("travel"));
    assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"]);
    // Closed: its members hidden.
    h.get_by_label("Show or hide Travel").click();
    settle(&mut h, &mut persist, 7.0);
    assert!(h.query_by_label("Inner / Trip, 2").is_none());
    h.get_by_label("Show or hide Travel").click();
    settle(&mut h, &mut persist, 8.0);

    // A set never inside itself, nor inside a set below it.
    run(
        &mut h,
        "library.collection.move",
        json!({ "id": "travel", "set": "inner" }),
    );
    run(
        &mut h,
        "library.collection.move",
        json!({ "id": "inner", "set": "inner" }),
    );
    settle(&mut h, &mut persist, 9.0);
    let said = warnings(&h);
    assert!(
        said.contains("`travel` is inside") || said.contains("cannot hold itself"),
        "{said}"
    );
    assert!(
        said.contains("a set cannot hold itself (`inner`)"),
        "{said}"
    );

    // Undone: Home out of the set again.
    undo(&mut h, &mut persist, 10.0);
    h.get_by_label("Travel / Inner / Trip, 2");
    h.get_by_label("Home, 2");

    // Moved out, then the set deleted: its albums move up.
    run(
        &mut h,
        "library.collection.move",
        json!({ "id": "trip", "set": null }),
    );
    settle(&mut h, &mut persist, 11.0);
    assert_eq!(
        history.line().undo.last().unwrap().label.text,
        "Move “Trip” out of its set"
    );
    h.get_by_label("Travel / Inner, 0");
    undo(&mut h, &mut persist, 12.0);
    h.get_by_label("Travel / Inner / Trip, 2");
    run(
        &mut h,
        "library.collection.delete",
        json!({ "id": "inner" }),
    );
    settle(&mut h, &mut persist, 13.0);
    let kinds: Vec<(String, Option<String>)> = h
        .state()
        .library()
        .albums()
        .unwrap()
        .iter()
        .map(|a| (a.id.clone(), a.set.clone()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("home".to_string(), None),
            ("travel".to_string(), None),
            ("trip".to_string(), Some("travel".to_string())),
        ]
    );
    h.get_by_label("Travel / Trip, 2");
    // Undone: the nested set is back, its album in it.
    undo(&mut h, &mut persist, 14.0);
    h.get_by_label("Travel / Inner / Trip, 2");
    assert_eq!(
        albums(&h),
        [
            ("Home".to_string(), 2),
            ("Inner".to_string(), 2),
            ("Travel".to_string(), 2),
            ("Trip".to_string(), 2),
        ]
    );
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// A grid cell by its photo's file name.
fn cell_at(h: &Harness<'_, Shell>, name: &str) -> egui::Pos2 {
    h.get_by(|n| {
        n.role() == egui::accesskit::Role::Button && n.label().is_some_and(|l| l.contains(name))
    })
    .rect()
    .center()
}

/// Drags from `from` to `to` in a few moves, as a hand does; `over`
/// runs while the pointer is over `to`, before the drop.
fn drag_onto(
    h: &mut Harness<'static, Shell>,
    from: egui::Pos2,
    to: egui::Pos2,
    over: impl FnOnce(&Harness<'static, Shell>),
) {
    h.drag_at(from);
    h.settle();
    for i in 1..=6 {
        h.hover_at(from + (to - from) * (i as f32 / 6.0));
        h.settle();
    }
    h.settle();
    over(h);
    h.drop_at(to);
    h.settle();
}

#[test]
fn photos_dragged_onto_an_album_or_the_quick_collection_go_in_a_smart_album_refuses() {
    use helios_gui::library::DropOn;
    let root = temp("drop");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    let history = h.state().library_history();
    {
        let vault = persist.vault().clone();
        history.set_apply(Arc::new(move |changes, forward| {
            if forward {
                vault.replay(changes)
            } else {
                vault.revert(changes)
            }
        }));
    }
    h.get_by_label("Albums").click();
    settle(&mut h, &mut persist, 1.0);
    run(
        &mut h,
        "library.collection.create",
        json!({ "name": "Trip", "images": [id(3).hex()] }),
    );
    run(
        &mut h,
        "library.collection.create",
        json!({ "name": "Best", "kind": "smart", "rules": {"match": "all", "rules": [
            {"field": "rating", "op": ">=", "value": 3},
        ]} }),
    );
    run(
        &mut h,
        "library.collection.create",
        json!({ "kind": "set", "name": "Travel" }),
    );
    settle(&mut h, &mut persist, 2.0);
    let row = |h: &Harness<'_, Shell>, label: &str| h.get_by_label(label).rect().center();

    // The two selected photos dragged onto an album: highlighted while
    // over it, both in once dropped, one step, undone as one.
    h.state_mut()
        .library_mut()
        .select_ids(&[id(1).hex(), id(2).hex()]);
    settle(&mut h, &mut persist, 3.0);
    let before = steps(&h).len();
    let (from, to) = (cell_at(&h, "a.jpg"), row(&h, "Trip, 1"));
    drag_onto(&mut h, from, to, |h| {
        assert_eq!(
            h.state().library().drop_hover(),
            Some((DropOn::Album("trip".into()), true))
        );
        assert_eq!(
            egui_pop::api::bus::drag::shown(&h.ctx)
                .and_then(|s| s.hint)
                .as_deref(),
            Some("Add 2 photos")
        );
    });
    settle(&mut h, &mut persist, 4.0);
    assert_eq!(h.state().library().drop_hover(), None);
    h.get_by_label("Trip, 3");
    let s = steps(&h);
    assert_eq!(s.len(), before + 1, "{s:?}");
    assert_eq!(s.last().unwrap(), "Add 2 photos to “Trip”");
    assert_eq!(
        h.state().library().selection(),
        [id(1).hex(), id(2).hex()],
        "the selection stays"
    );
    let undone = history.undo(
        &egui_pop::api::history::Request::new(helios_gui::library_history::LIBRARY),
        &egui_pop::model::commands::Origin::User,
    );
    assert!(
        matches!(undone, egui_pop::api::history::Answer::Done(Ok(_))),
        "{undone:?}"
    );
    settle(&mut h, &mut persist, 5.0);
    h.get_by_label("Trip, 1");

    // Onto a smart album: refused while over it, with the reason, and
    // nothing changes once dropped.
    let before = steps(&h).len();
    let reason = "Not here: a smart album's rules choose its photos";
    let (from, to) = (cell_at(&h, "a.jpg"), row(&h, "⚙ Best, 1"));
    drag_onto(&mut h, from, to, |h| {
        assert_eq!(
            h.state().library().drop_hover(),
            Some((DropOn::Album("best".into()), false))
        );
        assert_eq!(
            egui_pop::api::bus::drag::shown(&h.ctx)
                .and_then(|s| s.hint)
                .as_deref(),
            Some(reason)
        );
    });
    settle(&mut h, &mut persist, 6.0);
    assert_eq!(steps(&h).len(), before);
    assert!(warnings(&h).contains(reason), "{}", warnings(&h));
    h.get_by_label("⚙ Best, 1");

    // Onto a set: refused the same way.
    let (from, to) = (cell_at(&h, "a.jpg"), row(&h, "Travel, 0"));
    drag_onto(&mut h, from, to, |h| {
        assert_eq!(
            h.state().library().drop_hover(),
            Some((DropOn::Album("travel".into()), false))
        );
    });
    settle(&mut h, &mut persist, 7.0);
    assert_eq!(steps(&h).len(), before);

    // A photo not selected dragged alone onto the quick collection: it
    // goes in, the selection stays.
    let (from, to) = (cell_at(&h, "c.nef"), row(&h, &quick_row(0)));
    drag_onto(&mut h, from, to, |h| {
        assert_eq!(
            h.state().library().drop_hover(),
            Some((DropOn::Quick("quick".into()), true))
        );
    });
    settle(&mut h, &mut persist, 8.0);
    assert_eq!(h.state().library().quick(), [id(3).hex()]);
    assert_eq!(
        steps(&h).last().unwrap(),
        "Add 1 photos to the quick collection"
    );
    assert_eq!(h.state().library().selection(), [id(1).hex(), id(2).hex()]);
    // The selection onto it: added, never taken out (B's toggle is not a
    // drop's).
    let before = steps(&h).len();
    let (from, to) = (cell_at(&h, "b.jpg"), row(&h, &quick_row(1)));
    drag_onto(&mut h, from, to, |_| {});
    settle(&mut h, &mut persist, 9.0);
    assert_eq!(h.state().library().quick_count(), 3);
    let (from, to) = (cell_at(&h, "b.jpg"), row(&h, &quick_row(3)));
    drag_onto(&mut h, from, to, |_| {});
    settle(&mut h, &mut persist, 10.0);
    assert_eq!(h.state().library().quick_count(), 3);
    assert_eq!(steps(&h).len(), before + 1);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// While photos are dragged, every declared target that takes them is
/// highlighted at once, wherever the pointer is: the albums and the
/// quick collection of Explore's rows; a smart album and a set, which
/// refuse them, are not. Under the pointer the album row is the target,
/// and let go, the photos go in it alone, as its declared command.
/// Every wait is bounded (the drag's fixed passes, `settle`).
#[test]
fn a_photo_drag_highlights_every_declared_taker_and_not_the_refusing_rows() {
    let root = temp("drop-highlight");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    h.get_by_label("Albums").click();
    settle(&mut h, &mut persist, 1.0);
    run(
        &mut h,
        "library.collection.create",
        json!({ "name": "Trip", "images": [id(3).hex()] }),
    );
    run(
        &mut h,
        "library.collection.create",
        json!({ "name": "Best", "kind": "smart", "rules": {"match": "all", "rules": [
            {"field": "rating", "op": ">=", "value": 3},
        ]} }),
    );
    run(
        &mut h,
        "library.collection.create",
        json!({ "kind": "set", "name": "Travel" }),
    );
    settle(&mut h, &mut persist, 2.0);
    h.state_mut()
        .library_mut()
        .select_ids(&[id(1).hex(), id(2).hex()]);
    settle(&mut h, &mut persist, 3.0);
    let (from, to) = (
        cell_at(&h, "a.jpg"),
        h.get_by_label("Trip, 1").rect().center(),
    );
    drag_onto(&mut h, from, to, |h| {
        let shown = egui_pop::api::bus::drag::shown(&h.ctx).expect("a drag shown");
        assert_eq!(shown.target.as_deref(), Some("library.album:trip"));
        let accepting = &shown.accepting;
        assert!(
            accepting.iter().any(|a| a == "library.album:trip"),
            "{accepting:?}"
        );
        assert!(
            accepting.iter().any(|a| a.starts_with("library.quick:")),
            "the quick collection too, not under the pointer: {accepting:?}"
        );
        for refusing in ["library.album:best", "library.album:travel"] {
            assert!(
                !accepting.iter().any(|a| a == refusing),
                "{refusing} refuses photos: not highlighted, {accepting:?}"
            );
        }
    });
    settle(&mut h, &mut persist, 4.0);
    h.get_by_label("Trip, 3");
    h.get_by_label("⚙ Best, 1");
    assert!(egui_pop::api::bus::drag::shown(&h.ctx).is_none());
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The search filter's photos and facet counts are read through the
/// desktop's node off the frame: the frame that takes the query does not
/// wait for them, a coming frame shows what the node answered.
#[test]
fn the_filter_is_read_through_the_node_and_shown_at_a_coming_frame() {
    let root = temp("off-frame");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    h.state_mut()
        .library_mut()
        .set_filter(Filter::parse("camera:R5"));
    for i in 0..3 {
        h.settle();
        persist.frame(h.state_mut(), f64::from(i));
        if persist.busy() {
            break;
        }
    }
    assert!(persist.busy(), "the query's read waits for a coming frame");
    assert!(h.state().library().facets().is_none(), "not shown yet");
    persist.settle(h.state_mut());
    h.settle();
    assert_eq!(grid(&h), ["c.nef"]);
    let facets = h.state().library().facets().cloned().unwrap();
    assert_eq!(facets.count("camera", "R5"), 1);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The grid's photos are read through the node's cursor, each window kept
/// in the read cache until an event names one of its photos.
#[test]
fn the_grid_is_read_through_the_nodes_cursor_and_its_cache() {
    let root = temp("cursor-cache");
    let path = vault_file(&root);
    let (h, persist) = window(&root, &path);
    let reader = persist.reader();
    let read = reader.cache().stats();
    assert!(read.misses >= 1 && read.entries >= 1, "{read:?}");
    // A rating set by another writer of this process: its event drops
    // the window naming the photo.
    persist
        .vault()
        .apply(
            &[helios_vault::Command::set(id(2), RATING, json!(5))],
            "test",
            None,
            1,
        )
        .unwrap();
    let seq = persist.bus().last_seq();
    assert!(
        reader
            .cache()
            .wait_seen(seq, std::time::Duration::from_secs(10)),
        "the cache hears the vault's events"
    );
    assert!(reader.cache().stats().entries < read.entries);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The library read again for the host (an import, a disk plugged in) is
/// read off the frame, and its files handed over once shown.
#[test]
fn the_library_read_again_is_read_off_the_frame() {
    let root = temp("refill");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    persist.ask_fill(h.state(), true);
    assert!(persist.busy(), "read on a thread of its own");
    assert!(persist.take_filled().is_none(), "not shown yet");
    persist.settle(h.state_mut());
    h.settle();
    assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"]);
    assert_eq!(persist.take_filled().map(|f| f.len()), Some(3));
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The Library's filter history and the Folders section's counts go
/// through the desktop's node: while another writer holds the vault
/// file locked, the frames that write the history and ask the counts do
/// not wait for it; once it lets go, the write is kept and the counts
/// shown.
#[test]
fn a_vault_held_locked_does_not_delay_the_filter_history_the_folders_or_the_albums() {
    use helios_vault::Store as _;
    let root = temp("held");
    let path = vault_file(&root);
    let (config, ws) = workspace(&root);
    let (mut h, mut persist) = open(&config, &ws, &path);
    settle(&mut h, &mut persist, 1.0);
    assert!(
        h.state().library().filter_history().is_some(),
        "read through the node"
    );

    // Another writer holds the vault's file.
    let mut other = SqliteStore::open(&path).unwrap();
    other.begin().unwrap();
    other
        .set_document("library/elsewhere", "held", Some(&json!(true)))
        .unwrap();
    run(
        &mut h,
        "library.filter.pin",
        json!({ "query": "camera:R5", "pinned": true }),
    );
    h.get_by_label("Physical").click();
    h.state_mut()
        .library_mut()
        .edit_album(helios_gui::library::AlbumEdit::QuickToggle {
            id: "quick".into(),
            images: vec![id(1).hex()],
        });
    let mut slowest = std::time::Duration::ZERO;
    for i in 0..3 {
        let started = std::time::Instant::now();
        h.settle();
        persist.frame(h.state_mut(), 2.0 + f64::from(i));
        slowest = slowest.max(started.elapsed());
    }
    assert!(
        persist.busy(),
        "the write waits for the vault, not the frame"
    );
    assert!(
        slowest < std::time::Duration::from_secs(1),
        "a frame waited {slowest:?} for the vault"
    );

    // Let go: the history is kept, the folders counted.
    other.rollback().unwrap();
    drop(other);
    settle(&mut h, &mut persist, 10.0);
    assert!(h.state().library().folder_tree().is_some());
    let kept = persist
        .vault()
        .library_document(
            helios_gui::recent_filters::NS,
            helios_gui::recent_filters::KEY,
        )
        .unwrap()
        .unwrap();
    assert!(kept.to_string().contains("camera:R5"), "{kept}");
    // The quick collection changed once, one step of the history.
    assert_eq!(persist.vault().quick_collection().unwrap(), [id(1).hex()]);
    assert_eq!(h.state().library().quick().len(), 1);
    assert_eq!(
        h.state()
            .library_history()
            .line()
            .undo
            .last()
            .unwrap()
            .label
            .text,
        "Add 1 photos to the quick collection"
    );
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// Some stored fields of photo `n`, as the vault holds them.
fn stored(persist: &Persist<SqliteStore>, n: u8, names: &[&str]) -> Vec<Value> {
    let row = persist
        .vault()
        .fields_of(&[id(n)], names)
        .unwrap()
        .remove(0);
    names
        .iter()
        .map(|f| row.get(*f).cloned().unwrap_or(Value::Null))
        .collect()
}

#[test]
fn selection_commands_and_marks_pasted_merged_or_overwriting() {
    use helios_vault::fields::{TAGS, TITLE};
    let root = temp("batch");
    let path = vault_file(&root);
    {
        // The first photo titled and tagged, the third taken a day later
        // and tagged.
        let mut store = SqliteStore::open(&path).unwrap();
        store
            .set_field(&id(1), TITLE, Some(&json!("Dawn")))
            .unwrap();
        store
            .set_field(&id(1), TAGS, Some(&json!(["trip"])))
            .unwrap();
        store
            .set_field(&id(3), CAPTURED, Some(&json!(86_400 * 2)))
            .unwrap();
        store
            .set_field(&id(3), TAGS, Some(&json!(["old"])))
            .unwrap();
    }
    let (mut h, mut persist) = window(&root, &path);
    let selection = |h: &Harness<'_, Shell>| h.state().library().selection();

    // In the grid: Ctrl+I inverts, Ctrl+Shift+A selects none.
    h.state_mut().library_mut().select_ids(&[id(1).hex()]);
    run(&mut h, "helios.vault.focus", json!(null));
    h.settle();
    h.key_press_modifiers(egui::Modifiers::CTRL, Key::I);
    // The key queues the command; the next frame runs it.
    h.settle();
    h.settle();
    assert_eq!(selection(&h), [id(2).hex(), id(3).hex()]);
    h.key_press_modifiers(egui::Modifiers::CTRL | egui::Modifiers::SHIFT, Key::A);
    h.settle();
    h.settle();
    assert!(selection(&h).is_empty());

    // The same day as the first photo: the second, not the third.
    h.state_mut().library_mut().select_ids(&[id(1).hex()]);
    let out = answer(&mut h, "library.select.similar", json!({ "by": "day" }));
    assert_eq!(out["selected"], 2, "{out}");
    assert_eq!(selection(&h), [id(1).hex(), id(2).hex()]);

    // The first photo's marks merged on the third: its tag stays.
    h.state_mut().library_mut().select_ids(&[id(1).hex()]);
    let copied = answer(&mut h, "library.marks.copy", json!({}));
    assert_eq!(copied["title"], "Dawn", "{copied}");
    let out = answer(
        &mut h,
        "library.marks.paste",
        json!({ "images": [id(3).hex()] }),
    );
    assert_eq!(out["images"], 1, "{out}");
    settle(&mut h, &mut persist, 2.0);
    let names = [RATING, LABELS, TAGS, TITLE];
    assert_eq!(
        stored(&persist, 3, &names),
        [
            json!(3),
            json!(["red"]),
            json!(["old", "trip"]),
            json!("Dawn")
        ]
    );

    // The second photo's (one star, nothing else) overwriting the third's
    // labels, tags and title on the selection; its stars stay.
    answer(
        &mut h,
        "library.marks.copy",
        json!({ "image": id(2).hex() }),
    );
    h.state_mut().library_mut().select_ids(&[id(3).hex()]);
    answer(
        &mut h,
        "library.marks.paste",
        json!({ "mode": "overwrite", "marks": ["labels", "tags", "title"] }),
    );
    settle(&mut h, &mut persist, 4.0);
    let after = stored(&persist, 3, &names);
    assert_eq!(after[0], json!(3));
    for v in &after[1..] {
        assert!(
            v.is_null() || v.as_array().is_some_and(Vec::is_empty),
            "{after:?}"
        );
    }
    assert_eq!(h.state().library().entry(&id(3).hex()).unwrap().title, None);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// Opens the photo menu on `name`'s cell in the grid, as a right click.
fn photo_menu_on(h: &mut Harness<'static, Shell>, name: &str) {
    h.query_all_by(|n| {
        n.role() == egui::accesskit::Role::Button && n.label().is_some_and(|l| l.contains(name))
    })
    .next()
    .unwrap_or_else(|| panic!("{name}'s cell in the grid"))
    .click_secondary();
    for _ in 0..3 {
        h.run();
    }
}

/// The photo menu's Select ▸ and marks entries (L7), clicked through
/// AccessKit: marks copied from one photo and pasted on another,
/// replacing its own, then the selection inverted. Paste is greyed
/// until something is copied.
#[test]
fn the_photo_menu_copies_and_pastes_marks_and_inverts_the_selection() {
    use helios_vault::fields::{TAGS, TITLE};
    let root = temp("batch-menu");
    let path = vault_file(&root);
    {
        let mut store = SqliteStore::open(&path).unwrap();
        store
            .set_field(&id(1), TITLE, Some(&json!("Dawn")))
            .unwrap();
        store
            .set_field(&id(1), TAGS, Some(&json!(["trip"])))
            .unwrap();
        store
            .set_field(&id(3), TAGS, Some(&json!(["old"])))
            .unwrap();
    }
    let (mut h, mut persist) = window(&root, &path);
    let enabled = |h: &Harness<'static, Shell>, label: &str| {
        !h.get_by_label(label).accesskit_node().is_disabled()
    };

    // Nothing copied yet: the pastes are greyed.
    h.state_mut().library_mut().select_ids(&[id(1).hex()]);
    h.settle();
    photo_menu_on(&mut h, "a.jpg");
    assert!(!enabled(&h, "Paste Marks"), "paste with nothing copied");
    assert!(!enabled(&h, "Paste Marks, Replacing"));
    h.get_by_label("Copy Marks").click();
    h.settle();
    h.settle();
    let copied = h.state().library().copied_marks().cloned();
    assert_eq!(copied.map(|c| c.from), Some(id(1).hex()), "copied from a");

    // Pasted on the third, replacing: its tag "old" gone.
    h.state_mut().library_mut().select_ids(&[id(3).hex()]);
    h.settle();
    photo_menu_on(&mut h, "c.nef");
    h.get_by_label("Paste Marks, Replacing").click();
    h.settle();
    settle(&mut h, &mut persist, 2.0);
    assert_eq!(
        stored(&persist, 3, &[RATING, LABELS, TAGS, TITLE]),
        [json!(3), json!(["red"]), json!(["trip"]), json!("Dawn")]
    );

    // Select ▸ Invert Selection: the first two.
    photo_menu_on(&mut h, "c.nef");
    h.get_by_label("Select").hover();
    h.run();
    h.run();
    h.get_by_label("Invert Selection").click();
    h.settle();
    h.settle();
    assert_eq!(h.state().library().selection(), [id(1).hex(), id(2).hex()]);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// Edit > the selection and marks commands (L7): declared in the bar's
/// Edit menu with their arguments, Select Similar ▸ a submenu, the keys
/// shown the keymap's.
#[test]
fn the_edit_menu_lists_the_selection_and_marks_commands() {
    let root = temp("batch-edit-menu");
    let path = vault_file(&root);
    let (mut h, persist) = window(&root, &path);
    let items = h.state_mut().menu_items("app.menu.edit");
    let rows = items.as_array().unwrap();
    let row = |title: &str| {
        rows.iter()
            .find(|r| r["title"] == title)
            .unwrap_or_else(|| panic!("no {title} in Edit: {items:#}"))
    };
    assert_eq!(row("Select None")["id"], "library.select.none");
    let keys = |title: &str| row(title)["keys"].as_str().unwrap_or_default().to_string();
    assert!(
        keys("Select None").contains("Shift"),
        "{}",
        keys("Select None")
    );
    assert!(
        keys("Select None").ends_with('A'),
        "{}",
        keys("Select None")
    );
    assert_eq!(row("Invert Selection")["id"], "library.select.invert");
    assert!(
        keys("Invert Selection").ends_with('I'),
        "{}",
        keys("Invert Selection")
    );
    assert_eq!(row("Copy Marks")["id"], "library.marks.copy");
    assert_eq!(row("Paste Marks")["args"], json!({ "mode": "merge" }));
    assert_eq!(
        row("Paste Marks, Replacing")["args"],
        json!({ "mode": "overwrite" })
    );
    let similar = rows
        .iter()
        .find(|r| r["kind"] == "submenu" && r["label"] == "Select Similar")
        .unwrap_or_else(|| panic!("no Select Similar ▸ in Edit: {items:#}"));
    let by: Vec<&Value> = similar["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| &r["args"]["by"])
        .collect();
    assert_eq!(by, [&json!("day"), &json!("stack")]);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The library's history as the desktop wires it: undo and redo move the
/// vault's rows.
fn undo_through_vault(h: &Harness<'static, Shell>, persist: &Persist<SqliteStore>) {
    let vault = persist.vault().clone();
    h.state()
        .library_history()
        .set_apply(Arc::new(move |changes, forward| {
            if forward {
                vault.replay(changes)
            } else {
                vault.revert(changes)
            }
        }));
}

#[test]
fn a_paste_of_marks_is_one_step_and_undo_gives_each_photo_its_own_back() {
    use helios_vault::fields::TAGS;
    let root = temp("paste-undo");
    let path = vault_file(&root);
    {
        let mut store = SqliteStore::open(&path).unwrap();
        store
            .set_field(&id(1), TAGS, Some(&json!(["trip"])))
            .unwrap();
        store
            .set_field(&id(3), TAGS, Some(&json!(["old"])))
            .unwrap();
    }
    let (mut h, mut persist) = window(&root, &path);
    undo_through_vault(&h, &persist);
    let names = [RATING, LABELS, TAGS];
    let both =
        |persist: &Persist<SqliteStore>| [stored(persist, 1, &names), stored(persist, 3, &names)];
    // Three stars and two, a red label each, a tag each of their own.
    let before = both(&persist);
    assert_eq!(before[0], [json!(3), json!(["red"]), json!(["trip"])]);
    assert_eq!(before[1], [json!(0), json!(["red"]), json!(["old"])]);

    // The second photo's marks (one star, nothing else) overwrite both.
    answer(
        &mut h,
        "library.marks.copy",
        json!({ "image": id(2).hex() }),
    );
    let out = answer(
        &mut h,
        "library.marks.paste",
        json!({ "images": [id(1).hex(), id(3).hex()], "mode": "overwrite",
                "marks": ["rating", "labels", "tags"] }),
    );
    assert_eq!(out["images"], 2, "{out}");
    settle(&mut h, &mut persist, 2.0);
    let pasted = both(&persist);
    for photo in &pasted {
        assert_eq!(photo[0], json!(1), "{pasted:?}");
        for v in &photo[1..] {
            assert!(
                v.is_null() || v.as_array().is_some_and(Vec::is_empty),
                "{pasted:?}"
            );
        }
    }
    // One step for the whole paste.
    assert_eq!(steps(&h), ["Paste marks on 2 photos"]);

    // Undone: each photo its own rating, label and tag again.
    walk(&mut h, &mut persist, false, 10.0);
    assert_eq!(both(&persist), before);
    assert!(steps(&h).is_empty());
    // Redone: the paste again.
    walk(&mut h, &mut persist, true, 20.0);
    assert_eq!(both(&persist), pasted);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_grid_s_mark_keys_are_steps_ctrl_z_undoes_and_redo_puts_back() {
    let root = temp("mark-keys");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    undo_through_vault(&h, &persist);
    let rating = |persist: &Persist<SqliteStore>, n| stored(persist, n, &[RATING])[0].clone();

    // 5 pressed on the first two photos: 5 stars on both, one step.
    h.state_mut()
        .library_mut()
        .select_ids(&[id(1).hex(), id(2).hex()]);
    run(&mut h, "helios.vault.focus", json!(null));
    h.settle();
    h.key_press(Key::Num5);
    h.settle();
    settle(&mut h, &mut persist, 2.0);
    assert_eq!(
        (rating(&persist, 1), rating(&persist, 2)),
        (json!(5), json!(5))
    );
    assert_eq!(steps(&h), ["Rate 2 photos"]);
    // P picks them: a step of its own.
    h.key_press(Key::P);
    h.settle();
    settle(&mut h, &mut persist, 4.0);
    assert_eq!(stored(&persist, 1, &[PICKED])[0], json!(true));
    assert_eq!(steps(&h), ["Rate 2 photos", "Flag 2 photos"]);

    // Ctrl+Z in the grid takes the pick back, then the stars: each photo
    // its own again (3 and 1).
    // The user's walk runs off the frame: wait for it to land.
    let ctrl_z = |h: &mut Harness<'static, Shell>, persist: &mut Persist<SqliteStore>, at| {
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
        h.settle();
        let history = h.state().library_history();
        assert!(history.wait_idle(std::time::Duration::from_secs(10)));
        settle(h, persist, at);
    };
    ctrl_z(&mut h, &mut persist, 6.0);
    assert!(stored(&persist, 1, &[PICKED])[0] != json!(true));
    ctrl_z(&mut h, &mut persist, 40.0);
    assert_eq!(
        (rating(&persist, 1), rating(&persist, 2)),
        (json!(3), json!(1))
    );
    assert!(steps(&h).is_empty());
    let entry = |h: &Harness<'static, Shell>, n: u8| {
        h.state().library().entry(&id(n).hex()).map(|e| e.rating)
    };
    assert_eq!((entry(&h, 1), entry(&h, 2)), (Some(3), Some(1)));

    // Redo: the stars again.
    walk(&mut h, &mut persist, true, 60.0);
    assert_eq!(
        (rating(&persist, 1), rating(&persist, 2)),
        (json!(5), json!(5))
    );
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn delete_removes_the_selection_from_the_library_and_undo_puts_it_back() {
    use egui_pop::api::history::{Answer, Request};
    let root = temp("remove");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    // As the desktop wires it: undo and redo move the vault's rows.
    let history = h.state().library_history();
    {
        let vault = persist.vault().clone();
        history.set_apply(Arc::new(move |changes, forward| {
            if forward {
                vault.replay(changes)
            } else {
                vault.revert(changes)
            }
        }));
    }
    // The desktop's loop: the vault's event reads the library again.
    let refill = |h: &mut Harness<'static, Shell>, persist: &mut Persist<SqliteStore>, at| {
        settle(h, persist, at);
        // The vault\'s event heard: `library.changed` reads the Library again.
        settle(h, persist, at + 10.0);
    };
    let in_library =
        |persist: &Persist<SqliteStore>, n| persist.vault().in_library(&id(n)).unwrap();

    // Delete in the grid, on the first and third photos.
    h.state_mut()
        .library_mut()
        .select_ids(&[id(1).hex(), id(3).hex()]);
    run(&mut h, "helios.vault.focus", json!(null));
    h.settle();
    h.key_press(Key::Delete);
    h.settle();
    h.settle();
    refill(&mut h, &mut persist, 1.0);
    assert!(!in_library(&persist, 1) && !in_library(&persist, 3));
    assert!(in_library(&persist, 2));
    assert_eq!(grid(&h), ["b.jpg"]);
    assert_eq!(
        history.line().undo.last().unwrap().label.text,
        "Remove 2 photos from the Library"
    );
    // Its marks and its file stay: only the flag moved.
    assert_eq!(persist.vault().locations(&id(1)).unwrap().len(), 1);

    // Undone: both back in the grid.
    let undone = history.undo(
        &Request::new(helios_gui::library_history::LIBRARY),
        &egui_pop::model::commands::Origin::User,
    );
    assert!(matches!(undone, Answer::Done(Ok(_))), "{undone:?}");
    refill(&mut h, &mut persist, 30.0);
    assert!(in_library(&persist, 1) && in_library(&persist, 3));
    assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"]);

    // By an agent, naming a photo.
    let out = answer(&mut h, "library.remove", json!({ "images": [id(2).hex()] }));
    assert_eq!(out["removed"], 1, "{out}");
    refill(&mut h, &mut persist, 60.0);
    assert_eq!(grid(&h), ["a.jpg", "c.nef"]);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn move_to_trash_asks_then_puts_the_photos_in_the_library_trash_every_file_kept() {
    use egui::Modifiers;
    use helios_library::photo_trash;
    let root = temp("trash");
    let backup = root.join("backup");
    // The first two at the top, the third on a backup volume.
    let path = vault_with(&root, |n, name| {
        if n == 3 {
            Location {
                volume: Some(VolumeId("uuid:backup".into())),
                ..Location::seen(backup.join(name), 10, 1, 1)
            }
        } else {
            Location::seen(root.join(name), 10, 1, 1)
        }
    });
    std::fs::create_dir_all(&backup).unwrap();
    for file in [root.join("a.jpg"), root.join("b.jpg"), backup.join("c.nef")] {
        std::fs::write(file, b"photo").unwrap();
    }
    let (mut h, mut persist) = window(&root, &path);
    let refill = |h: &mut Harness<'static, Shell>, persist: &mut Persist<SqliteStore>, at| {
        settle(h, persist, at);
        persist.ask_fill(h.state(), true);
        settle(h, persist, at + 10.0);
    };

    // Ctrl+Alt+Shift+Delete on two: the question first, saying what the
    // trash means; nothing moved yet.
    h.state_mut()
        .library_mut()
        .select_ids(&[id(1).hex(), id(3).hex()]);
    run(&mut h, "helios.vault.focus", json!(null));
    h.settle();
    h.key_press_modifiers(
        Modifiers::CTRL | Modifiers::ALT | Modifiers::SHIFT,
        Key::Delete,
    );
    settle(&mut h, &mut persist, 1.0);
    assert_eq!(
        main_dialog(&h).as_deref(),
        Some("Move 2 photos to the Trash?")
    );
    let detail = answer(&mut h, "dialog.current", json!(null)).to_string();
    assert!(detail.contains("Every copy stays"), "{detail}");

    // Confirmed: the photos leave the Library for its trash, every file
    // where it was, a storage place's as much as the others.
    run(&mut h, "dialog.answer", json!({ "answer": "primary" }));
    refill(&mut h, &mut persist, 5.0);
    assert_eq!(grid(&h), ["b.jpg"]);
    assert!(root.join("a.jpg").exists() && backup.join("c.nef").exists());
    let vault = persist.vault();
    assert!(!vault.in_library(&id(1)).unwrap() && !vault.in_library(&id(3)).unwrap());
    let trashed: Vec<String> = photo_trash::list(&**vault)
        .unwrap()
        .into_iter()
        .map(|t| t.image)
        .collect();
    assert_eq!(trashed.len(), 2);
    assert!(trashed.contains(&id(1).hex()) && trashed.contains(&id(3).hex()));
    assert!(
        helios_library::trash::list(&**vault).unwrap().is_empty(),
        "no file job"
    );

    // Restored: back in the Library.
    photo_trash::restore(&**vault, &[id(1)], "test", 6).unwrap();
    refill(&mut h, &mut persist, 20.0);
    assert_eq!(grid(&h), ["a.jpg", "b.jpg"]);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// Explore's Trash view, driven through AccessKit: the photos in the
/// Library trash, the oldest first, with their size and the total against
/// the quota; Restore puts the one chosen back; Empty Trash… asks first,
/// then purges, every file to the (test) system trash. A delete sends the
/// quota the settings say: at 0 GB, the photo is purged at once.
#[test]
fn the_trash_view_lists_restores_and_empties_after_a_question() {
    use helios_gui::library::trash_view;
    use helios_library::photo_trash;
    let root = temp("trash-view");
    let bin = root.join("bin");
    let path = vault_with(&root, |_, name| Location::seen(root.join(name), 10, 1, 1));
    for name in ["a.jpg", "b.jpg", "c.nef"] {
        std::fs::write(root.join(name), b"photo").unwrap();
    }
    helios_library::trash::redirect(Some(bin.clone()));
    let (mut h, mut persist) = window(&root, &path);
    let refill = |h: &mut Harness<'static, Shell>, persist: &mut Persist<SqliteStore>, at| {
        settle(h, persist, at);
        persist.ask_fill(h.state(), true);
        settle(h, persist, at + 10.0);
    };

    // A delete with a quota of 0 GB: in the trash, then purged at once.
    trash_view::set_quota_gb(Some(0.0));
    run(
        &mut h,
        "library.trash",
        json!({ "images": [id(2).hex()], "confirmed": true }),
    );
    refill(&mut h, &mut persist, 1.0);
    trash_view::set_quota_gb(None);
    let vault = persist.vault().clone();
    assert!(
        photo_trash::is_purged(&*vault, &id(2)).unwrap(),
        "quota sent"
    );
    assert!(!root.join("b.jpg").exists() && bin.join("b.jpg").exists());

    // Two photos in the trash, c.nef first.
    photo_trash::trash(&*vault, &[id(3)], "test", 100).unwrap();
    photo_trash::trash(&*vault, &[id(1)], "test", 200).unwrap();
    // Every photo gone from the Library: Explore stays for the trash.
    h.state_mut().library_mut().ask_trash_list();
    refill(&mut h, &mut persist, 20.0);
    assert!(grid(&h).is_empty(), "{:?}", grid(&h));

    // The view: Explore's Trash mode, clicked.
    h.get_by_label("Trash").click();
    settle(&mut h, &mut persist, 40.0);
    settle(&mut h, &mut persist, 50.0);
    let rows: Vec<String> = h
        .query_all_by_label_contains(", 10 B")
        .filter_map(|n| n.accesskit_node().label())
        .collect();
    assert_eq!(rows, ["c.nef, 10 B", "a.jpg, 10 B"], "oldest first");
    h.get_by_label_contains("2 photos, 20 B of 18.6 GiB");

    // Restore: a.jpg chosen, then the button.
    h.get_by_label("a.jpg, 10 B").click();
    settle(&mut h, &mut persist, 60.0);
    h.get_by_label("Restore").click();
    refill(&mut h, &mut persist, 70.0);
    assert!(vault.in_library(&id(1)).unwrap(), "restored");
    assert_eq!(grid(&h), ["a.jpg"]);
    settle(&mut h, &mut persist, 90.0);
    assert!(h.query_by_label("a.jpg, 10 B").is_none(), "out of the view");
    h.get_by_label("c.nef, 10 B");

    // Empty Trash…: asked first, naming how many and for good.
    h.get_by_label("Empty Trash…").click();
    settle(&mut h, &mut persist, 100.0);
    assert_eq!(
        main_dialog(&h).as_deref(),
        Some("Empty the Trash of 1 photos (1 MB)?")
    );
    let detail = answer(&mut h, "dialog.current", json!(null)).to_string();
    assert!(detail.contains("every copy, on every node"), "{detail}");
    assert!(root.join("c.nef").exists(), "nothing yet");
    run(&mut h, "dialog.answer", json!({ "answer": "primary" }));
    settle(&mut h, &mut persist, 110.0);
    settle(&mut h, &mut persist, 120.0);
    assert!(photo_trash::is_purged(&*vault, &id(3)).unwrap());
    assert!(!root.join("c.nef").exists() && bin.join("c.nef").exists());
    assert!(photo_trash::list(&*vault).unwrap().is_empty());
    h.get_by_label("The Trash is empty");
    helios_library::trash::redirect(None);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// A write the Library asks (a turn) is a deferred request
/// (`library.write`): asked while the Library is borrowed, heard after
/// the drawing in the same pass, its write waiting for the node by the
/// host's turn; then written.
#[test]
fn a_turn_asked_in_the_library_is_heard_in_the_pass_it_is_made() {
    use helios_vault::rotation::{ROTATION, quarter_turns};
    let root = temp("turn-pass");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    settle(&mut h, &mut persist, 1.0);
    assert!(!persist.busy(), "nothing waits before the ask");
    h.state_mut().library_mut().select_ids(&[id(1).hex()]);
    run(&mut h, "helios.vault.focus", json!(null));
    h.settle();
    settle(&mut h, &mut persist, 1.5);
    assert!(!persist.busy(), "nothing waits before the key");
    // Ctrl+] in the grid, seen while the Library draws: one pass, the
    // ask heard after the drawing.
    h.key_press_modifiers(egui::Modifiers::CTRL, Key::CloseBracket);
    h.step();
    assert_eq!(h.state().app().handle().asks_waiting(), 0, "heard");
    assert!(persist.busy(), "its write waits for the node");
    settle(&mut h, &mut persist, 2.0);
    let rows = persist.vault().fields_of(&[id(1)], &[ROTATION]).unwrap();
    assert_eq!(quarter_turns(rows[0].get(ROTATION)), 1);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn ctrl_brackets_rotate_the_selection_and_undo_turns_it_back() {
    use egui_pop::api::history::{Answer, Request};
    use helios_vault::rotation::{ROTATION, quarter_turns};
    let root = temp("rotate");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    // As the desktop wires it: undo and redo move the vault's rows.
    let history = h.state().library_history();
    {
        let vault = persist.vault().clone();
        history.set_apply(Arc::new(move |changes, forward| {
            if forward {
                vault.replay(changes)
            } else {
                vault.revert(changes)
            }
        }));
    }
    let turns = |persist: &Persist<SqliteStore>, n| {
        let rows = persist.vault().fields_of(&[id(n)], &[ROTATION]).unwrap();
        quarter_turns(rows[0].get(ROTATION))
    };
    let shown = |h: &Harness<'static, Shell>, n: u8| {
        h.state().library().entry(&id(n).hex()).unwrap().rotation
    };
    // A landscape thumbnail for the first photo.
    let thumb = |h: &Harness<'static, Shell>| {
        let sink = h.state().library_thumbnails();
        let image =
            helios_core::Image::from_fn(helios_core::Region::sized(600, 400), 4, |_, _, _| 0.2);
        sink.send((id(1).hex(), image)).unwrap();
    };
    thumb(&h);
    settle(&mut h, &mut persist, 0.5);
    let wide = h.state().library().thumb_size(&id(1).hex()).unwrap();
    assert!(wide[0] > wide[1], "{wide:?}");

    // Ctrl+] in the grid, on the first and third photos.
    h.state_mut()
        .library_mut()
        .select_ids(&[id(1).hex(), id(3).hex()]);
    run(&mut h, "helios.vault.focus", json!(null));
    h.settle();
    h.key_press_modifiers(egui::Modifiers::CTRL, Key::CloseBracket);
    settle(&mut h, &mut persist, 1.0);
    settle(&mut h, &mut persist, 5.0);
    assert_eq!(
        (turns(&persist, 1), turns(&persist, 2), turns(&persist, 3)),
        (1, 0, 1)
    );
    assert_eq!(shown(&h, 1), 1, "the vault's event shows the turn");
    assert_eq!(
        history.line().undo.last().unwrap().label.text,
        "Rotate 2 photos right"
    );
    // Its thumbnail turns in place, nothing read again (the pictures
    // held turn with the photo).
    assert_eq!(
        h.state().library().thumb_size(&id(1).hex()),
        Some([wide[1], wide[0]])
    );

    // Ctrl+[ twice: three quarters clockwise from upright.
    for at in [10.0, 20.0] {
        h.key_press_modifiers(egui::Modifiers::CTRL, Key::OpenBracket);
        settle(&mut h, &mut persist, at);
    }
    assert_eq!(turns(&persist, 1), 3);

    // Undone: one quarter back to the right.
    let undone = history.undo(
        &Request::new(helios_gui::library_history::LIBRARY),
        &egui_pop::model::commands::Origin::User,
    );
    assert!(matches!(undone, Answer::Done(Ok(_))), "{undone:?}");
    settle(&mut h, &mut persist, 30.0);
    // The vault\'s event heard: `library.changed` reads the Library again.
    settle(&mut h, &mut persist, 40.0);
    assert_eq!(turns(&persist, 1), 0);
    assert_eq!(shown(&h, 1), 0, "the Library read again shows it");

    // By an agent, naming a photo; then reset.
    let out = answer(
        &mut h,
        "library.rotateLeft",
        json!({ "images": [id(2).hex()] }),
    );
    assert_eq!(out["rotated"], 1, "{out}");
    settle(&mut h, &mut persist, 50.0);
    assert_eq!(turns(&persist, 2), 3);
    answer(
        &mut h,
        "library.resetRotation",
        json!({ "images": [id(2).hex()] }),
    );
    settle(&mut h, &mut persist, 60.0);
    assert_eq!(turns(&persist, 2), 0);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn ctrl_quote_duplicates_the_selection_and_the_grid_counts_versions() {
    let root = temp("duplicate");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    let heads = |persist: &Persist<SqliteStore>, n| persist.vault().heads(&id(n)).unwrap().len();
    let badge = |h: &Harness<'static, Shell>, n: u8| {
        h.state()
            .library()
            .badges_of(&h.ctx, &id(n).hex())
            .into_iter()
            .find(|b| b.ends_with("versions"))
    };
    assert_eq!(badge(&h, 1), None, "one cell, no versions yet");

    // Ctrl+' in the grid, on the first photo.
    h.state_mut().library_mut().select_ids(&[id(1).hex()]);
    run(&mut h, "helios.vault.focus", json!(null));
    h.settle();
    h.key_press_modifiers(egui::Modifiers::CTRL, Key::Quote);
    settle(&mut h, &mut persist, 1.0);
    settle(&mut h, &mut persist, 5.0);
    assert_eq!(heads(&persist, 1), 1, "a photo never edited: its copy");
    h.key_press_modifiers(egui::Modifiers::CTRL, Key::Quote);
    settle(&mut h, &mut persist, 10.0);
    assert_eq!((heads(&persist, 1), heads(&persist, 2)), (2, 0));
    assert_eq!(badge(&h, 1).as_deref(), Some("2 versions"));

    // By an agent, from the original, naming a photo.
    let out = answer(
        &mut h,
        "library.duplicateOriginal",
        json!({ "images": [id(1).hex()] }),
    );
    assert_eq!(out["duplicated"], 1, "{out}");
    settle(&mut h, &mut persist, 20.0);
    assert_eq!(heads(&persist, 1), 3);
    assert_eq!(badge(&h, 1).as_deref(), Some("3 versions"));

    // The Library read again counts them the same.
    persist.ask_fill(h.state(), true);
    settle(&mut h, &mut persist, 30.0);
    assert_eq!(badge(&h, 1).as_deref(), Some("3 versions"));
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The versions strip shows a render of each head (L10): it asks one
/// per (photo, version), shows each as it lands (here a flat colour a
/// head, as the host's render thread would send), and a click on head 2
/// through AccessKit makes it current, one history step. Snapshots of
/// the grid cell with its versions badge and of the strip.
#[test]
fn the_versions_strip_shows_a_render_of_each_head() {
    use crate::shot::Shots as _;
    use helios_gui::head_render::VersionRender;
    let root = temp("versions-renders");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    let history = h.state().library_history();
    let photo = id(1).hex();
    h.state_mut()
        .library_mut()
        .select_ids(std::slice::from_ref(&photo));
    // Two copies of the current edit (the first makes the photo's first
    // edit), then one of the original: three heads.
    for (command, at) in [
        ("library.duplicate", 1.0),
        ("library.duplicate", 5.0),
        ("library.duplicateOriginal", 9.0),
    ] {
        answer(&mut h, command, json!({ "images": [photo] }));
        settle(&mut h, &mut persist, at);
        settle(&mut h, &mut persist, at + 2.0);
    }
    let heads = persist.vault().heads(&id(1)).unwrap();
    assert_eq!(heads.len(), 3, "{heads:?}");
    settle(&mut h, &mut persist, 13.0);
    settle(&mut h, &mut persist, 14.0);
    let heads = h.state().library().versions_of(&photo).map(<[_]>::to_vec);
    let heads = heads.expect("the strip's heads read");
    assert_eq!(heads.len(), 3);

    // One render asked per head, none again while they are on their way.
    let asked = h.state_mut().library_mut().take_version_requests();
    let mut versions: Vec<_> = asked
        .iter()
        .map(|(i, v, _)| (i.clone(), v.clone()))
        .collect();
    versions.sort();
    let mut expected: Vec<_> = heads
        .iter()
        .map(|hd| (photo.clone(), hd.version.clone()))
        .collect();
    expected.sort();
    assert_eq!(versions, expected, "{asked:?}");
    settle(&mut h, &mut persist, 14.0);
    assert!(
        h.state_mut()
            .library_mut()
            .take_version_requests()
            .is_empty()
    );

    // Each head's render lands: a colour a head, as its edit would differ.
    let sink = h.state().library().version_sink();
    let colours = [[200, 60, 40], [60, 160, 60], [50, 90, 210]];
    for (hd, rgb) in heads.iter().zip(colours) {
        sink.send(VersionRender {
            id: photo.clone(),
            version: hd.version.clone(),
            picture: Ok(helios_thumbs::Rgb8 {
                width: 48,
                height: 32,
                pixels: rgb.repeat(48 * 32),
            }),
        });
    }
    settle(&mut h, &mut persist, 15.0);
    for hd in &heads {
        assert_eq!(
            h.state().library().version_render(&photo, &hd.version),
            Some([48, 32]),
            "head {} drawn from its own render",
            hd.number
        );
    }

    // Snapshots: the cell with its badge, the strip with its three heads.
    let names: Vec<String> = heads
        .iter()
        .map(|hd| {
            // As the strip names a head: its label, "Copy" for a copy.
            let label = hd
                .label
                .as_deref()
                .filter(|l| *l != helios_vault::versions::DUPLICATE_LABEL)
                .unwrap_or("Copy");
            format!("{} {label}", hd.number)
        })
        .collect();
    h.get_by_label(&names[0]).scroll_to_me();
    h.run();
    let mut results = egui_kittest::SnapshotResults::new();
    // The cell: its name, then its badges said after it.
    let cell = h
        .query_all_by_label_contains("3 versions")
        .filter(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with("a.jpg"))
        })
        .map(|n| n.rect())
        .max_by(|a, b| a.area().total_cmp(&b.area()))
        .expect("the photo's cell");
    results.add(h.try_shot_of("library-versions-badge-pop-dark-1x", cell));
    let strip = names
        .iter()
        .map(|n| h.get_by_label(n).rect())
        .reduce(egui::Rect::union)
        .unwrap();
    results.add(h.try_shot_of("library-versions-strip-pop-dark-1x", strip.expand(4.0)));
    drop(results);

    // A click on head 2 through AccessKit: it becomes current, one step.
    let steps = history.line().undo.len();
    h.get_by_label(&names[1]).click();
    settle(&mut h, &mut persist, 20.0);
    settle(&mut h, &mut persist, 21.0);
    let current = persist.vault().current_head(&id(1)).unwrap().unwrap();
    assert_eq!(current.id.hex(), heads[1].version);
    let line = history.line();
    assert_eq!(line.undo.len(), steps + 1, "one history step");
    assert_eq!(line.undo.last().unwrap().label.text, "Switch version");
    // The heads are the same versions: their renders stay.
    settle(&mut h, &mut persist, 25.0);
    assert!(
        h.state()
            .library()
            .version_render(&photo, &heads[0].version)
            .is_some()
    );
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// Versions as cells (L10, L-C5 C): "Show Versions as Cells" checked
/// through AccessKit sets the pane's `versions` over the bus; a photo
/// with three heads then shows three cells named by their version, the
/// versions badge gone. A rating on one head's cell rates the photo;
/// opening head 2's cell makes it current, then opens the photo.
/// Snapshot of the three cells.
#[test]
fn versions_show_as_cells_and_a_cell_opens_its_head() {
    use crate::shot::Shots as _;
    let root = temp("versions-cells");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    let photo = id(1).hex();
    h.state_mut()
        .library_mut()
        .select_ids(std::slice::from_ref(&photo));
    for (command, at) in [
        ("library.duplicate", 1.0),
        ("library.duplicate", 5.0),
        ("library.duplicateOriginal", 9.0),
    ] {
        answer(&mut h, command, json!({ "images": [photo] }));
        settle(&mut h, &mut persist, at);
        settle(&mut h, &mut persist, at + 2.0);
    }
    assert_eq!(persist.vault().heads(&id(1)).unwrap().len(), 3);
    assert!(
        h.query_all_by_label_contains("3 versions").next().is_some(),
        "the badge"
    );

    h.get_by_label("Show Versions as Cells").click();
    settle(&mut h, &mut persist, 13.0);
    settle(&mut h, &mut persist, 14.0);
    assert_eq!(
        h.state().library().results().versions,
        helios_template::VersionsShown::Cells
    );
    let cells = |h: &Harness<'static, Shell>| {
        (1..=3)
            .map(|n| {
                h.query_all_by_label_contains(&format!("a.jpg, version {n}"))
                    .map(|c| c.rect())
                    .max_by(|a, b| a.area().total_cmp(&b.area()))
                    .unwrap_or_else(|| panic!("the cell of version {n}"))
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(cells(&h).len(), 3);
    assert!(
        h.query_all_by_label_contains("3 versions").next().is_none(),
        "no badge"
    );
    assert!(h.query_all_by_label_contains("version 4").next().is_none());
    // The heads listed for the cells' renders.
    let heads = h.state().library().versions_of(&photo).map(<[_]>::to_vec);
    let heads = heads.expect("the heads listed for the cells");
    assert_eq!(heads.len(), 3);
    let shot = cells(&h).into_iter().reduce(egui::Rect::union).unwrap();
    let mut results = egui_kittest::SnapshotResults::new();
    results.add(h.try_shot_of("library-versions-cells-pop-dark-1x", shot.expand(4.0)));
    drop(results);

    // A rating on head 3's cell rates the photo: every cell shows it.
    h.query_all_by_label_contains("a.jpg, version 3")
        .max_by(|a, b| a.rect().area().total_cmp(&b.rect().area()))
        .unwrap()
        .click();
    settle(&mut h, &mut persist, 16.0);
    assert_eq!(
        h.state().library().selection(),
        std::slice::from_ref(&photo),
        "the photo selected"
    );
    run(&mut h, "helios.vault.focus", json!(null));
    h.settle();
    h.key_press(Key::Num5);
    settle(&mut h, &mut persist, 17.0);
    assert_eq!(h.state().library().entry(&photo).unwrap().rating, 5);

    // Head 2's cell opened: head 2 current, then the photo opens.
    let _ = h.state_mut().library_mut().take_activated();
    h.query_all_by_label_contains("a.jpg, version 2")
        .max_by(|a, b| a.rect().area().total_cmp(&b.rect().area()))
        .unwrap()
        .click();
    settle(&mut h, &mut persist, 18.0);
    run(&mut h, "helios.vault.focus", json!(null));
    h.settle();
    h.key_press(Key::Enter);
    settle(&mut h, &mut persist, 20.0);
    settle(&mut h, &mut persist, 22.0);
    let current = persist.vault().current_head(&id(1)).unwrap().unwrap();
    assert_eq!(current.id.hex(), heads[1].version, "head 2 current");
    assert_eq!(
        h.state_mut().library_mut().take_activated(),
        Some(photo.clone()),
        "the photo opened"
    );
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The versions strip (L10): the photo under the cursor with two
/// versions lists them, the newest current; a click on the first makes
/// it current through the node; "Remove Version…" asks, removes the copy,
/// and undo brings it back.
#[test]
fn the_versions_strip_switches_and_a_removed_copy_comes_back_with_undo() {
    use egui_pop::api::history::{Answer, Request};
    let root = temp("versions-strip");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    let history = h.state().library_history();
    {
        let vault = persist.vault().clone();
        history.set_apply(Arc::new(move |changes, forward| {
            if forward {
                vault.replay(changes)
            } else {
                vault.revert(changes)
            }
        }));
    }
    let photo = id(1).hex();
    h.state_mut()
        .library_mut()
        .select_ids(std::slice::from_ref(&photo));
    for at in [1.0, 5.0] {
        answer(&mut h, "library.duplicate", json!({ "images": [photo] }));
        settle(&mut h, &mut persist, at);
    }
    assert_eq!(persist.vault().heads(&id(1)).unwrap().len(), 2);
    // The strip asks the photo's heads, then shows them.
    settle(&mut h, &mut persist, 8.0);
    settle(&mut h, &mut persist, 9.0);
    let listed = h.state().library().versions_of(&photo).map(<[_]>::to_vec);
    let listed = listed.expect("the strip's heads read");
    assert_eq!(listed.len(), 2);
    assert!(listed[1].current, "the newest is current: {listed:?}");
    let first = listed[0].version.clone();

    // A click on the first version makes it current. The strip ends the
    // Filters' scroll: scrolled into view first, as a hand would (the
    // search's Advanced toggle takes a line of its own in this narrow
    // panel, and the strip falls under the status bar).
    h.get_by_label("1 Copy").scroll_to_me();
    h.run();
    h.get_by_label("1 Copy").click();
    settle(&mut h, &mut persist, 12.0);
    settle(&mut h, &mut persist, 13.0);
    let current = persist.vault().current_head(&id(1)).unwrap().unwrap();
    assert_eq!(current.id.hex(), first);
    assert_eq!(
        history.line().undo.last().unwrap().label.text,
        "Switch version"
    );
    let listed = h.state().library().versions_of(&photo).map(<[_]>::to_vec);
    assert!(listed.is_some_and(|l| l[0].current), "the strip follows");

    // Remove Version… on it: asked first, then the copy goes.
    let out = answer(&mut h, "library.removeVersion", json!({}));
    assert_eq!(out["asked"], true, "{out}");
    assert_eq!(out["version"], json!(first));
    settle(&mut h, &mut persist, 15.0);
    assert_eq!(
        persist.vault().heads(&id(1)).unwrap().len(),
        2,
        "asked only"
    );
    let out = answer(
        &mut h,
        "library.removeVersion",
        json!({ "image": photo, "version": first, "confirmed": true }),
    );
    assert_eq!(out["asked"], false, "{out}");
    settle(&mut h, &mut persist, 20.0);
    assert_eq!(persist.vault().heads(&id(1)).unwrap().len(), 1);
    assert_eq!(h.state().library().heads_of(&photo), None, "no badge left");
    assert_eq!(
        history.line().undo.last().unwrap().label.text,
        "Remove version"
    );
    assert!(
        answer_err(&mut h, "library.removeVersion", json!({ "image": photo })),
        "a photo keeps one version"
    );

    // Undone: the copy is back.
    let undone = history.undo(
        &Request::new(helios_gui::library_history::LIBRARY),
        &egui_pop::model::commands::Origin::User,
    );
    assert!(matches!(undone, Answer::Done(Ok(_))), "{undone:?}");
    settle(&mut h, &mut persist, 30.0);
    assert_eq!(persist.vault().heads(&id(1)).unwrap().len(), 2);
    // The vault\'s event heard: `library.changed` reads the Library again.
    settle(&mut h, &mut persist, 40.0);
    settle(&mut h, &mut persist, 45.0);
    assert_eq!(
        h.state().library().heads_of(&photo),
        Some(2),
        "the Library read again counts the copy"
    );
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn photos_are_grouped_topped_and_ungrouped_each_undone_and_redone() {
    use egui_pop::api::history::{Answer, Request};
    let root = temp("manual-stacks");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    let history = h.state().library_history();
    {
        let vault = persist.vault().clone();
        history.set_apply(Arc::new(move |changes, forward| {
            if forward {
                vault.replay(changes)
            } else {
                vault.revert(changes)
            }
        }));
    }
    let (a, b) = (id(1).hex(), id(2).hex());
    let stack_of = |h: &Harness<'static, Shell>, image: &str| {
        h.state()
            .library()
            .entry(image)
            .and_then(|e| e.stack.as_ref())
            .map(|s| (s.top.clone(), s.count))
    };
    let request = Request::new(helios_gui::library_history::LIBRARY);
    let user = egui_pop::model::commands::Origin::User;

    // Group into Stack: the selection, the cursor's photo on top.
    h.state_mut()
        .library_mut()
        .select_ids(&[a.clone(), b.clone()]);
    let out = answer(&mut h, "library.stack.group", json!({}));
    assert_eq!(out["grouped"], 2, "{out}");
    for at in [1.0, 5.0, 9.0] {
        settle(&mut h, &mut persist, at);
    }
    let stack = persist.vault().stack_of(&id(1)).unwrap().expect("grouped");
    assert_eq!(stack.top, b, "the cursor's photo on top");
    assert_eq!(stack_of(&h, &a), Some((b.clone(), 2)), "the grid shows it");
    assert_eq!(
        history.line().undo.last().unwrap().label.text,
        "Group 2 photos into a stack"
    );

    // Move to Top of Stack.
    let out = answer(&mut h, "library.stack.top", json!({ "image": a }));
    assert_eq!(out["stack"], json!(stack.id), "{out}");
    for at in [12.0, 15.0, 18.0] {
        settle(&mut h, &mut persist, at);
    }
    assert_eq!(persist.vault().stack(&stack.id).unwrap().unwrap().top, a);
    assert_eq!(stack_of(&h, &b), Some((a.clone(), 2)));
    assert_eq!(
        history.line().undo.last().unwrap().label.text,
        "Move to top of stack"
    );
    // Undone: the former top is back; redone: the new one.
    let undone = history.undo(&request, &user);
    assert!(matches!(undone, Answer::Done(Ok(_))), "{undone:?}");
    assert_eq!(persist.vault().stack(&stack.id).unwrap().unwrap().top, b);
    let redone = history.redo(&request, &user);
    assert!(matches!(redone, Answer::Done(Ok(_))), "{redone:?}");
    assert_eq!(persist.vault().stack(&stack.id).unwrap().unwrap().top, a);

    // Unstack: the stack goes, the photos stay.
    let out = answer(&mut h, "library.stack.ungroup", json!({ "images": [b] }));
    assert_eq!(out["ungrouped"], 1, "{out}");
    for at in [21.0, 24.0, 27.0] {
        settle(&mut h, &mut persist, at);
    }
    assert!(persist.vault().stacks().unwrap().is_empty());
    assert_eq!(stack_of(&h, &a), None, "the grid follows");
    assert_eq!(history.line().undo.last().unwrap().label.text, "Unstack");
    assert!(
        answer_err(&mut h, "library.stack.ungroup", json!({ "images": [b] })),
        "in no stack now"
    );

    // Undone: the stack is back, and the Library read again shows it.
    let undone = history.undo(&request, &user);
    assert!(matches!(undone, Answer::Done(Ok(_))), "{undone:?}");
    assert_eq!(persist.vault().stacks().unwrap().len(), 1);
    // The vault\'s event heard: `library.changed` reads the Library again.
    for at in [30.0, 35.0, 40.0] {
        settle(&mut h, &mut persist, at);
    }
    assert_eq!(stack_of(&h, &b), Some((a.clone(), 2)));
    // Undone twice more: the top, then the grouping.
    for _ in 0..2 {
        let undone = history.undo(&request, &user);
        assert!(matches!(undone, Answer::Done(Ok(_))), "{undone:?}");
    }
    assert!(persist.vault().stacks().unwrap().is_empty(), "ungrouped");
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// "Pair RAW+JPEG Files" on two photos: one cell remains, the step
/// undone shows two again and redone one; "Unpair Files" splits them.
#[test]
fn two_photos_are_paired_into_one_cell_and_the_step_undone() {
    use egui_pop::api::history::{Answer, Request};
    let root = temp("pairs");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    let history = h.state().library_history();
    {
        let vault = persist.vault().clone();
        history.set_apply(Arc::new(move |changes, forward| {
            if forward {
                vault.replay(changes)
            } else {
                vault.revert(changes)
            }
        }));
    }
    // a.jpg at the top, c.nef in `raw`: no pair by name, two photos
    // given are paired as they are, the raw the photo.
    let (jpeg, raw) = (id(1).hex(), id(3).hex());
    let request = Request::new(helios_gui::library_history::LIBRARY);
    let user = egui_pop::model::commands::Origin::User;
    let mut clock = 1.0;
    let mut refill = |h: &mut Harness<'static, Shell>, persist: &mut Persist<SqliteStore>| {
        for _ in 0..3 {
            settle(h, persist, clock);
            clock += 4.0;
        }
        // The vault\'s event heard: `library.changed` reads the Library again.
        for _ in 0..3 {
            settle(h, persist, clock);
            clock += 4.0;
        }
    };
    let shown =
        |h: &Harness<'static, Shell>, image: &str| h.state().library().entry(image).is_some();

    h.state_mut()
        .library_mut()
        .select_ids(&[jpeg.clone(), raw.clone()]);
    let out = answer(&mut h, "library.files.pair", json!({}));
    assert_eq!(out["asked"], 2, "{out}");
    refill(&mut h, &mut persist);
    assert_eq!(
        persist.vault().photo_of(&id(1)).unwrap().map(|f| f.photo),
        Some(id(3)),
        "the JPEG is the raw's file"
    );
    assert!(shown(&h, &raw) && !shown(&h, &jpeg), "one cell remains");
    assert_eq!(
        history.line().undo.last().unwrap().label.text,
        "Pair 1 RAW+JPEG files"
    );

    // Undone: two cells; redone: one.
    let undone = history.undo(&request, &user);
    assert!(matches!(undone, Answer::Done(Ok(_))), "{undone:?}");
    refill(&mut h, &mut persist);
    assert_eq!(persist.vault().photo_of(&id(1)).unwrap(), None);
    assert!(shown(&h, &raw) && shown(&h, &jpeg), "two cells again");
    let redone = history.redo(&request, &user);
    assert!(matches!(redone, Answer::Done(Ok(_))), "{redone:?}");
    refill(&mut h, &mut persist);
    assert!(!shown(&h, &jpeg), "one cell again");

    // Unpair Files on the photo: two photos, one step.
    let out = answer(&mut h, "library.files.unpair", json!({ "images": [raw] }));
    assert_eq!(out["asked"], 1, "{out}");
    refill(&mut h, &mut persist);
    assert!(shown(&h, &raw) && shown(&h, &jpeg), "unpaired");
    assert_eq!(
        history.line().undo.last().unwrap().label.text,
        "Unpair files"
    );
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// Whether a command, run as `answer` runs it, failed.
fn answer_err(h: &mut Harness<'static, Shell>, id: &str, args: Value) -> bool {
    match h.state_mut().run(id, args, Origin::User) {
        Err(_) => true,
        Ok(out) if out != json!({ "queued": true }) => false,
        Ok(_) => {
            h.settle();
            h.state()
                .history()
                .into_iter()
                .rev()
                .find(|r| r.id == id)
                .is_some_and(|r| r.result.is_err())
        }
    }
}

/// Ctrl+Z walks the library's history off the frame: while another
/// writer holds the vault, each frame stays short, the step shows undone
/// and in progress, a second Ctrl+Z queues behind the first, and both land
/// in order once the vault is released. A walk the vault refuses is put
/// back, said in a toast.
#[test]
fn ctrl_z_walks_the_library_off_the_frame_while_the_vault_is_held() {
    use helios_vault::rotation::{ROTATION, quarter_turns};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    let root = temp("held-undo");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    // As the desktop wires it, through a writer another one may hold.
    let history = h.state().library_history();
    let held = Arc::new(Mutex::new(()));
    let refuse = Arc::new(AtomicBool::new(false));
    {
        let (vault, held, refuse) = (persist.vault().clone(), held.clone(), refuse.clone());
        history.set_apply(Arc::new(move |changes, forward| {
            let _writer = held.lock().unwrap();
            if refuse.load(Ordering::SeqCst) {
                return Err("the vault is read-only".into());
            }
            if forward {
                vault.replay(changes)
            } else {
                vault.revert(changes)
            }
        }));
    }
    let turns = |persist: &Persist<SqliteStore>| {
        let rows = persist.vault().fields_of(&[id(1)], &[ROTATION]).unwrap();
        quarter_turns(rows[0].get(ROTATION))
    };
    h.state_mut().library_mut().select_ids(&[id(1).hex()]);
    run(&mut h, "helios.vault.focus", json!(null));
    h.settle();
    for at in [1.0, 5.0] {
        h.key_press_modifiers(egui::Modifiers::CTRL, Key::CloseBracket);
        settle(&mut h, &mut persist, at);
    }
    assert_eq!(turns(&persist), 2);
    assert_eq!(history.line().undo.len(), 2);

    // Held: two Ctrl+Z, each frame short; the line moves at once.
    let writer = held.lock().unwrap();
    for _ in 0..2 {
        let start = Instant::now();
        h.key_press_modifiers(egui::Modifiers::CTRL, Key::Z);
        h.settle();
        assert!(
            start.elapsed() < Duration::from_millis(500),
            "a frame waited on the vault: {:?}",
            start.elapsed()
        );
    }
    let line = history.line();
    assert_eq!((line.undo.len(), line.redo.len()), (0, 2), "{line:?}");
    assert!(line.redo.iter().all(|s| s.in_progress), "{line:?}");
    assert_eq!(history.in_flight().len(), 2);
    assert!(
        h.state()
            .status_text()
            .is_some_and(|t| t.starts_with("Undoing")),
        "{:?}",
        h.state().status_text()
    );
    assert_eq!(turns(&persist), 2, "nothing written while held");
    drop(writer);
    assert!(history.wait_idle(Duration::from_secs(30)));
    settle(&mut h, &mut persist, 10.0);
    assert_eq!(turns(&persist), 0, "both undone, in order");
    assert!(history.line().redo.iter().all(|s| !s.in_progress));

    // Redone, refused: the step goes back where it was, with a toast.
    refuse.store(true, Ordering::SeqCst);
    run(&mut h, "edit.redo", json!(null));
    h.settle();
    assert!(history.wait_idle(Duration::from_secs(30)));
    settle(&mut h, &mut persist, 20.0);
    let line = history.line();
    assert_eq!((line.undo.len(), line.redo.len()), (0, 2), "{line:?}");
    assert!(
        h.query_all_by_label_contains("Undo refused: the vault is read-only")
            .next()
            .is_some(),
        "the refusal toasted"
    );
    assert_eq!(turns(&persist), 0);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// A photo's tags, as the vault holds them.
fn tags_of(persist: &Persist<SqliteStore>, n: u8) -> Value {
    let rows = persist.vault().fields_of(&[id(n)], &["tags"]).unwrap();
    rows[0].get("tags").cloned().unwrap_or(Value::Null)
}

#[test]
fn the_sources_fold_by_keyboard_and_keep_one_choice_per_section() {
    let root = temp("sources");
    let path = vault_file(&root);
    {
        let mut store = SqliteStore::open(&path).unwrap();
        store
            .set_field(
                &id(1),
                "tags",
                // Two branches under Animals keep it a row of its own: one
                // holding a single branch is compacted with it.
                Some(&json!(["Animals|Dog", "Animals|Cat", "sea"])),
            )
            .unwrap();
    }
    let (mut h, mut persist) = window(&root, &path);
    let selected = |h: &Harness<'_, Shell>, label: &str| {
        let node = h.get_by_label(label).accesskit_node();
        node.toggled() == Some(egui::accesskit::Toggled::True) || node.is_selected() == Some(true)
    };

    // A branch of the keyword tree opens with Right and folds with Left
    // while its row has the keyboard.
    h.get_by_label("Keywords").click();
    settle(&mut h, &mut persist, 1.0);
    assert!(h.query_by_label("Dog, 1").is_none(), "closed at first");
    h.get_by_label("Animals, 1").focus();
    h.settle();
    h.key_press(Key::ArrowRight);
    settle(&mut h, &mut persist, 2.0);
    h.get_by_label("Dog, 1");
    h.key_press(Key::ArrowLeft);
    settle(&mut h, &mut persist, 3.0);
    assert!(h.query_by_label("Dog, 1").is_none(), "folded again");

    // A folder and a keyword chosen together: both scopes hold, each
    // row highlighted in its mode. The explorer shows one mode at a time
    // (#5593 V2, `docs/design/library.md`, "V2, the explorer"): the
    // keyword is chosen once the switch is back on Keywords.
    h.get_by_label("Physical").click();
    settle(&mut h, &mut persist, 4.0);
    let top = root.to_string_lossy().into_owned();
    // The top row compacts the chain of folders above the photos, its
    // segments joined by ` / ` (Visual Studio Code's explorer).
    let chain = root
        .components()
        .filter(|c| !matches!(c, std::path::Component::RootDir))
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(" / ");
    let folder = format!("{chain}, 3");
    // A row named by its whole chain, wider than the side bar where the
    // temporary folder's path is long (Windows): chosen as assistive
    // technology does, not at its centre, which may lie past the bar.
    h.get_by_label(&folder).click_accesskit();
    settle(&mut h, &mut persist, 5.0);
    h.get_by_label("Keywords").click();
    settle(&mut h, &mut persist, 6.0);
    h.get_by_label("sea, 1").click();
    settle(&mut h, &mut persist, 7.0);
    assert_eq!(h.state().library().folder(), Some(top.clone()));
    assert_eq!(h.state().library().keyword().as_deref(), Some("sea"));
    assert_eq!(grid(&h), ["a.jpg"]);
    assert!(selected(&h, "sea, 1"), "the keyword highlighted");
    assert!(!selected(&h, "Animals, 1"));
    h.get_by_label("Physical").click();
    settle(&mut h, &mut persist, 8.0);
    assert!(selected(&h, &folder), "the folder stays highlighted");
    assert_eq!(h.state().library().keyword().as_deref(), Some("sea"));
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_keyword_tree_counts_scopes_tags_by_drag_and_renames_and_merges_with_undo() {
    use egui_pop::api::history::{Answer, Request};
    use helios_gui::library::DropOn;
    let root = temp("keywords");
    let path = vault_file(&root);
    {
        let mut store = SqliteStore::open(&path).unwrap();
        store
            .set_field(&id(1), "tags", Some(&json!(["Animals|Dog", "sea"])))
            .unwrap();
        store
            .set_field(&id(2), "tags", Some(&json!(["Animals|Cat"])))
            .unwrap();
    }
    let (mut h, mut persist) = window(&root, &path);
    let history = h.state().library_history();
    {
        let vault = persist.vault().clone();
        history.set_apply(Arc::new(move |changes, forward| {
            if forward {
                vault.replay(changes)
            } else {
                vault.revert(changes)
            }
        }));
    }
    let request = Request::new(helios_gui::library_history::LIBRARY);
    let user = egui_pop::model::commands::Origin::User;
    let row = |h: &Harness<'_, Shell>, label: &str| h.get_by_label(label).rect().center();

    // The tree: the top branches with their counts, a photo counted once
    // under Animals; a branch opens on its own branches.
    h.get_by_label("Keywords").click();
    settle(&mut h, &mut persist, 1.0);
    h.get_by_label("Animals, 2");
    h.get_by_label("sea, 1");
    assert!(h.query_by_label("Dog, 1").is_none(), "closed");
    h.get_by_label("Show or hide Animals").click();
    settle(&mut h, &mut persist, 2.0);
    h.get_by_label("Dog, 1");
    h.get_by_label("Cat, 1");

    // A click scopes the grid to a branch, with the other filters; again,
    // to the whole Library.
    h.get_by_label("Dog, 1").click();
    settle(&mut h, &mut persist, 3.0);
    assert_eq!(grid(&h), ["a.jpg"]);
    assert_eq!(
        h.state().library().keyword().as_deref(),
        Some("Animals|Dog")
    );
    h.get_by_label("Dog, 1").click();
    settle(&mut h, &mut persist, 4.0);
    assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"]);
    h.get_by_label("Animals, 2").click();
    settle(&mut h, &mut persist, 5.0);
    assert_eq!(grid(&h), ["a.jpg", "b.jpg"], "the branch and below");
    let listed = answer(&mut h, "library.keyword.list", json!({}));
    assert_eq!(listed["shown"], "Animals", "{listed}");
    assert_eq!(
        listed["keywords"][0],
        json!({ "path": "Animals", "count": 2 })
    );
    answer(&mut h, "library.keyword", json!({ "path": null }));
    settle(&mut h, &mut persist, 6.0);
    assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"]);

    // A branch dragged onto a photo tags it; photos dragged onto a
    // branch take it.
    let (from, to) = (row(&h, "sea, 1"), cell_at(&h, "c.nef"));
    drag_onto(&mut h, from, to, |h| {
        assert_eq!(
            egui_pop::api::bus::drag::shown(&h.ctx)
                .and_then(|s| s.hint)
                .as_deref(),
            Some("Tag 1 photos with sea")
        );
    });
    settle(&mut h, &mut persist, 7.0);
    assert_eq!(tags_of(&persist, 3), json!(["sea"]));
    h.get_by_label("sea, 2");
    let (from, to) = (cell_at(&h, "c.nef"), row(&h, "Cat, 1"));
    drag_onto(&mut h, from, to, |h| {
        assert_eq!(
            h.state().library().drop_hover(),
            Some((DropOn::Keyword("Animals|Cat".into()), true))
        );
        assert_eq!(
            egui_pop::api::bus::drag::shown(&h.ctx)
                .and_then(|s| s.hint)
                .as_deref(),
            Some("Tag 1 photos with Animals|Cat")
        );
    });
    settle(&mut h, &mut persist, 8.0);
    assert_eq!(tags_of(&persist, 3), json!(["Animals|Cat", "sea"]));
    h.get_by_label("Animals, 3");
    // Taken off through the branch's command (its menu's).
    let out = answer(
        &mut h,
        "library.keyword.remove",
        json!({ "keyword": "Animals", "images": [id(3).hex()] }),
    );
    assert_eq!(out["untagged"], 1, "{out}");
    settle(&mut h, &mut persist, 9.0);
    assert_eq!(tags_of(&persist, 3), json!(["sea"]));

    // Renamed, then merged: each one step for every photo, undone and
    // redone.
    let before = steps(&h).len();
    assert!(answer_err(
        &mut h,
        "library.keyword.rename",
        json!({ "from": "Animals", "to": "sea" })
    ));
    let out = answer(
        &mut h,
        "library.keyword.rename",
        json!({ "from": "Animals", "to": "Fauna" }),
    );
    assert_eq!(out["photos"], 2, "{out}");
    settle(&mut h, &mut persist, 10.0);
    assert_eq!(tags_of(&persist, 1), json!(["Fauna|Dog", "sea"]));
    assert_eq!(tags_of(&persist, 2), json!(["Fauna|Cat"]));
    assert_eq!(
        steps(&h).last().map(String::as_str),
        Some("Rename keyword Animals to Fauna")
    );
    h.get_by_label("Fauna, 2");
    let out = answer(
        &mut h,
        "library.keyword.merge",
        json!({ "from": "Fauna|Cat", "into": "sea" }),
    );
    assert_eq!(out["photos"], 1, "{out}");
    settle(&mut h, &mut persist, 12.0);
    assert_eq!(tags_of(&persist, 2), json!(["sea"]));
    assert_eq!(steps(&h).len(), before + 2, "{:?}", steps(&h));
    assert_eq!(
        steps(&h).last().map(String::as_str),
        Some("Merge keyword Fauna|Cat into sea")
    );
    let undone = history.undo(&request, &user);
    assert!(matches!(undone, Answer::Done(Ok(_))), "{undone:?}");
    assert_eq!(tags_of(&persist, 2), json!(["Fauna|Cat"]));
    let undone = history.undo(&request, &user);
    assert!(matches!(undone, Answer::Done(Ok(_))), "{undone:?}");
    assert_eq!(tags_of(&persist, 1), json!(["Animals|Dog", "sea"]));
    assert_eq!(tags_of(&persist, 2), json!(["Animals|Cat"]));
    let redone = history.redo(&request, &user);
    assert!(matches!(redone, Answer::Done(Ok(_))), "{redone:?}");
    assert_eq!(tags_of(&persist, 1), json!(["Fauna|Dog", "sea"]));
    // The Library read again shows the tree as the vault holds it.
    settle(&mut h, &mut persist, 13.0);
    persist.ask_fill(h.state(), true);
    for at in [14.0, 16.0, 18.0] {
        settle(&mut h, &mut persist, at);
    }
    h.get_by_label("Fauna, 2");
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// A keyword's synonyms set from its row's menu (through AccessKit): the
/// search finds its photos under them, the branch's tip lists them, and
/// Undo takes them back.
#[test]
fn a_keyword_s_synonyms_are_set_from_its_menu_found_and_undone() {
    use egui_pop::api::history::{Answer, Request};
    let root = temp("synonyms");
    let path = vault_file(&root);
    {
        let mut store = SqliteStore::open(&path).unwrap();
        store
            .set_field(&id(1), "tags", Some(&json!(["Animals|Dog"])))
            .unwrap();
        store
            .set_field(&id(2), "tags", Some(&json!(["Animals|Cat"])))
            .unwrap();
    }
    let (mut h, mut persist) = window(&root, &path);
    let history = h.state().library_history();
    {
        let vault = persist.vault().clone();
        history.set_apply(Arc::new(move |changes, forward| {
            if forward {
                vault.replay(changes)
            } else {
                vault.revert(changes)
            }
        }));
    }
    let request = Request::new(helios_gui::library_history::LIBRARY);
    let user = egui_pop::model::commands::Origin::User;
    let search = |h: &mut Harness<'static, Shell>, persist: &mut Persist<SqliteStore>, at: f64| {
        answer(h, "library.filter.clear", json!({}));
        settle(h, persist, at);
        answer(h, "library.filter.set", json!({ "query": "tag:hound" }));
        settle(h, persist, at + 0.5);
        grid(h)
    };

    h.get_by_label("Keywords").click();
    settle(&mut h, &mut persist, 1.0);
    h.get_by_label("Show or hide Animals").click();
    settle(&mut h, &mut persist, 2.0);
    assert!(
        search(&mut h, &mut persist, 3.0).is_empty(),
        "no synonym yet"
    );
    answer(&mut h, "library.filter.clear", json!({}));
    settle(&mut h, &mut persist, 4.0);

    // The branch's menu asks its synonyms in a form of one field.
    row_menu(&mut h, "Dog, 1");
    h.get_by_label("Synonyms…").click();
    settle(&mut h, &mut persist, 5.0);
    h.get(
        egui_kittest::kittest::By::new()
            .role(egui::accesskit::Role::TextInput)
            .label("Synonyms, separated by commas"),
    );
    run(
        &mut h,
        "dialog.answer",
        json!({ "values": { "synonyms": " hound, Mutt, hound " } }),
    );
    settle(&mut h, &mut persist, 6.0);
    settle(&mut h, &mut persist, 6.5);
    let listed = answer(&mut h, "library.keyword.list", json!({}));
    let dog = listed["keywords"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["path"] == "Animals|Dog")
        .cloned()
        .unwrap();
    assert_eq!(dog["synonyms"], json!(["hound", "Mutt"]), "{listed}");
    assert_eq!(
        steps(&h).last().map(String::as_str),
        Some("Set synonyms of keyword Animals|Dog")
    );
    assert_eq!(search(&mut h, &mut persist, 7.0), ["a.jpg"]);

    // Undone: the synonyms go, the search no longer finds the photo.
    let undone = history.undo(&request, &user);
    assert!(matches!(undone, Answer::Done(Ok(_))), "{undone:?}");
    assert!(search(&mut h, &mut persist, 8.0).is_empty(), "undone");
    let redone = history.redo(&request, &user);
    assert!(matches!(redone, Answer::Done(Ok(_))), "{redone:?}");
    assert_eq!(search(&mut h, &mut persist, 9.0), ["a.jpg"], "redone");
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// A photo's field, as the vault holds it.
fn field_of(persist: &Persist<SqliteStore>, n: u8, name: &str) -> Value {
    let rows = persist.vault().fields_of(&[id(n)], &[name]).unwrap();
    rows[0].get(name).cloned().unwrap_or(Value::Null)
}

#[test]
fn the_location_row_sets_a_typed_position_on_the_selection_and_ctrl_z_takes_it_back() {
    let root = temp("location");
    let path = vault_file(&root);
    {
        let mut store = SqliteStore::open(&path).unwrap();
        store
            .set_field(&id(1), "gps_lat", Some(&json!(10.5)))
            .unwrap();
        store
            .set_field(&id(1), "gps_lon", Some(&json!(-20.25)))
            .unwrap();
    }
    let (mut h, mut persist) = window(&root, &path);
    let history = h.state().library_history();
    {
        let vault = persist.vault().clone();
        history.set_apply(Arc::new(move |changes, forward| {
            if forward {
                vault.replay(changes)
            } else {
                vault.revert(changes)
            }
        }));
    }
    let two: Vec<String> = (1..=2).map(|n| id(n).hex()).collect();
    h.state_mut().library_mut().select_ids(&two);
    settle(&mut h, &mut persist, 1.0);
    // One has a position, the other none: mixed.
    let got = answer(&mut h, "library.metadata.get", json!({}));
    assert_eq!(got["gps"], "mixed", "{got}");
    let location = || (egui::accesskit::Role::TextInput, "Location");
    h.get_by_role_and_label(location().0, location().1).focus();
    h.run_steps(2);
    h.get_by_role_and_label(location().0, location().1)
        .type_text("45°45'50.4\"N, 4°50'8.5\"E");
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    settle(&mut h, &mut persist, 2.0);
    for n in 1..=2 {
        let lat = field_of(&persist, n, "gps_lat").as_f64().unwrap();
        let lon = field_of(&persist, n, "gps_lon").as_f64().unwrap();
        assert!(
            (lat - 45.764).abs() < 1e-3 && (lon - 4.8357).abs() < 1e-3,
            "{lat}, {lon}"
        );
    }
    let got = answer(&mut h, "library.metadata.get", json!({}));
    assert!(got["gps"]["lat"].is_number(), "shared now: {got}");
    let _ = h.get_by_label("Clear Location");
    // Ctrl+Z: one step back, each photo's own position again.
    walk(&mut h, &mut persist, false, 4.0);
    assert_eq!(field_of(&persist, 1, "gps_lat"), json!(10.5));
    assert_eq!(field_of(&persist, 2, "gps_lat"), Value::Null);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_metadata_section_edits_a_mixed_selection_as_one_step_with_templates() {
    use egui_pop::api::history::{Answer, Request};
    let root = temp("metadata");
    let path = vault_file(&root);
    {
        let mut store = SqliteStore::open(&path).unwrap();
        for (n, title) in [(1, "one"), (2, "two"), (3, "three")] {
            store
                .set_field(&id(n), "title", Some(&json!(title)))
                .unwrap();
        }
        store
            .set_field(&id(1), "tags", Some(&json!(["Animals|Dog", "sea"])))
            .unwrap();
    }
    let (mut h, mut persist) = window(&root, &path);
    let history = h.state().library_history();
    {
        let vault = persist.vault().clone();
        history.set_apply(Arc::new(move |changes, forward| {
            if forward {
                vault.replay(changes)
            } else {
                vault.revert(changes)
            }
        }));
    }
    let request = Request::new(helios_gui::library_history::LIBRARY);
    let user = egui_pop::model::commands::Origin::User;
    let all: Vec<String> = (1..=3).map(|n| id(n).hex()).collect();
    h.state_mut().library_mut().select_ids(&all);
    settle(&mut h, &mut persist, 1.0);

    // Three titles differ: mixed; no creator yet: shared (empty).
    h.get_by_label("3 photos selected");
    let got = answer(&mut h, "library.metadata.get", json!({}));
    assert_eq!(got["title"], "mixed", "{got}");
    assert_eq!(got["creator"], "", "{got}");
    assert_eq!(got["keywords"]["some"], json!(["Animals|Dog", "sea"]));

    // A creator typed for all, a keyword added and a branch taken off:
    // one step, the mixed titles kept.
    let before = steps(&h).len();
    let out = answer(
        &mut h,
        "library.metadata.set",
        json!({ "fields": { "creator": "Ann" },
                "keywords": { "add": ["Trips|2026"], "remove": ["Animals"] } }),
    );
    assert_eq!(out["photos"], 3, "{out}");
    settle(&mut h, &mut persist, 2.0);
    for n in 1..=3 {
        assert_eq!(field_of(&persist, n, "creator"), "Ann");
    }
    assert_eq!(field_of(&persist, 2, "title"), "two", "a mixed field kept");
    assert_eq!(field_of(&persist, 1, "tags"), json!(["Trips|2026", "sea"]));
    assert_eq!(field_of(&persist, 3, "tags"), json!(["Trips|2026"]));
    assert_eq!(steps(&h).len(), before + 1, "{:?}", steps(&h));
    assert_eq!(
        steps(&h).last().map(String::as_str),
        Some("Edit the metadata of 3 photos")
    );
    let got = answer(&mut h, "library.metadata.get", json!({}));
    assert_eq!(got["creator"], "Ann", "the vault's events shown: {got}");
    assert_eq!(got["keywords"]["all"], json!(["Trips|2026"]));

    // Undone and redone as one step.
    let undone = history.undo(&request, &user);
    assert!(matches!(undone, Answer::Done(Ok(_))), "{undone:?}");
    for n in 1..=3 {
        assert_eq!(field_of(&persist, n, "creator"), Value::Null);
    }
    assert_eq!(field_of(&persist, 1, "tags"), json!(["Animals|Dog", "sea"]));
    let redone = history.redo(&request, &user);
    assert!(matches!(redone, Answer::Done(Ok(_))), "{redone:?}");
    assert_eq!(field_of(&persist, 2, "creator"), "Ann");

    // Templates: read from the library, saved from what the selection
    // shares, applied to one photo as one step, deleted.
    settle(&mut h, &mut persist, 4.0);
    let listed = answer(&mut h, "library.metadata.template.list", json!({}));
    assert_eq!(listed["templates"], json!([]), "{listed}");
    let saved = answer(
        &mut h,
        "library.metadata.template.save",
        json!({ "name": "Wedding" }),
    );
    assert_eq!(saved["templates"], 1, "{saved}");
    let listed = answer(&mut h, "library.metadata.template.list", json!({}));
    assert_eq!(
        listed["templates"][0],
        json!({ "name": "Wedding", "fields": { "creator": "Ann" }, "keywords": ["Trips|2026"] })
    );
    answer(
        &mut h,
        "library.metadata.template.save",
        json!({ "name": "Rights", "fields": { "copyright": "© Ann" } }),
    );
    settle(&mut h, &mut persist, 5.0);
    let kept = persist
        .vault()
        .library_document("meta", "templates")
        .unwrap();
    assert_eq!(
        kept.as_ref()
            .map(|d| d["templates"].as_array().map_or(0, Vec::len)),
        Some(2),
        "{kept:?}"
    );
    let out = answer(
        &mut h,
        "library.metadata.template.apply",
        json!({ "name": "Rights", "images": [id(3).hex()] }),
    );
    assert_eq!(out["photos"], 1, "{out}");
    settle(&mut h, &mut persist, 6.0);
    assert_eq!(field_of(&persist, 3, "copyright"), "© Ann");
    assert_eq!(field_of(&persist, 2, "copyright"), Value::Null);
    let undone = history.undo(&request, &user);
    assert!(matches!(undone, Answer::Done(Ok(_))), "{undone:?}");
    assert_eq!(field_of(&persist, 3, "copyright"), Value::Null);
    let left = answer(
        &mut h,
        "library.metadata.template.delete",
        json!({ "name": "Rights" }),
    );
    assert_eq!(left["templates"], 1, "{left}");
    assert!(answer_err(
        &mut h,
        "library.metadata.template.apply",
        json!({ "name": "Rights" })
    ));
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// Whether the window paints its bars and the grid's cells: the main
/// menu, the status bar's zone and a cell per name are in the
/// accessibility tree.
fn paints(h: &Harness<'_, Shell>, cells: &[&str]) -> Result<(), String> {
    let button = |name: &str| {
        h.query_by(|n| {
            n.role() == egui::accesskit::Role::Button && n.label().is_some_and(|l| l.contains(name))
        })
        .is_some()
    };
    if h.query_all_by_label_contains("File").next().is_none() {
        return Err("no main menu".into());
    }
    let named = h
        .query_all_by(|n| n.label().is_some_and(|l| !l.is_empty()))
        .count();
    if named < 12 {
        return Err(format!("{named} named nodes only: the bars are not drawn"));
    }
    for name in cells {
        if !button(name) {
            return Err(format!("no cell for {name}"));
        }
    }
    Ok(())
}

/// The health check's fix for RAW+JPEG pairs (`library.files.pair` with
/// `all`) on a Library of three pairs and a lone photo, a paired JPEG
/// selected: the JPEGs leave the grid, and the window keeps painting its
/// bars and cells; a second window on the same workspace and vault (the
/// next launch) paints them too.
#[test]
fn the_window_keeps_painting_once_every_pair_is_made_and_on_the_next_launch() {
    let root = temp("pairs-all");
    let path = root.join("vault.db");
    {
        let mut store = SqliteStore::open(&path).unwrap();
        let photos: [(u8, &str, &str); 7] = [
            (1, "p1.nef", "nef"),
            (2, "p1.jpg", "jpg"),
            (3, "p2.nef", "nef"),
            (4, "p2.jpg", "jpg"),
            (5, "p3.nef", "nef"),
            (6, "p3.jpg", "jpg"),
            (7, "lone.jpg", "jpg"),
        ];
        for (n, name, kind) in photos {
            store
                .add_to_library(&Image {
                    id: id(n),
                    size: 10,
                    partial: ContentHash([n; 32]),
                })
                .unwrap();
            store
                .put_location(&id(n), &Location::seen(root.join(name), 10, 1, 1))
                .unwrap();
            for (field, value) in [
                (CAPTURED, json!(u64::from(n) * 100)),
                (CAMERA_MODEL, json!("Z 8")),
                (FILE_TYPE, json!(kind)),
            ] {
                store.set_field(&id(n), field, Some(&value)).unwrap();
            }
        }
    }
    let (config, workspace) = workspace(&root);
    let (mut h, mut persist) = open(&config, &workspace, &path);
    let mut clock = 1.0;
    let mut refill = |h: &mut Harness<'static, Shell>, persist: &mut Persist<SqliteStore>| {
        for _ in 0..3 {
            settle(h, persist, clock);
            clock += 4.0;
        }
        // The vault\'s event heard: `library.changed` reads the Library again.
        for _ in 0..3 {
            settle(h, persist, clock);
            clock += 4.0;
        }
    };
    refill(&mut h, &mut persist);
    assert_eq!(grid(&h).len(), 7, "{:?}", grid(&h));
    paints(&h, &["p1.nef", "p1.jpg", "lone.jpg"]).unwrap();

    // A JPEG about to leave the Library is selected.
    h.state_mut().library_mut().select_ids(&[id(2).hex()]);
    let out = answer(&mut h, "library.files.pair", json!({ "all": true }));
    assert!(out.get("asked").is_some(), "{out}");
    refill(&mut h, &mut persist);
    for n in [2, 4, 6] {
        assert!(
            persist.vault().photo_of(&id(n)).unwrap().is_some(),
            "JPEG {n} is its RAW's file"
        );
    }
    let mut left = grid(&h);
    left.sort();
    assert_eq!(left, ["lone.jpg", "p1.nef", "p2.nef", "p3.nef"]);
    paints(&h, &["p1.nef", "p2.nef", "p3.nef", "lone.jpg"]).unwrap();
    drop(h);
    drop(persist);

    // The next launch: the same workspace and vault.
    let (mut h, mut persist) = open(&config, &workspace, &path);
    let mut clock = 100.0;
    for _ in 0..4 {
        settle(&mut h, &mut persist, clock);
        clock += 4.0;
    }
    let mut left = grid(&h);
    left.sort();
    assert_eq!(left, ["lone.jpg", "p1.nef", "p2.nef", "p3.nef"]);
    paints(&h, &["p1.nef", "p2.nef", "p3.nef", "lone.jpg"]).unwrap();
}

/// A workspace kept on an empty album opens on it (the owner's
/// "0 photos" of 2026-11-15): what limits the grid shows as a chip by
/// the search, the empty grid says the album is empty, and its action
/// or the chip's removal shows every photo again.
#[test]
fn a_workspace_on_an_empty_album_says_so_and_shows_all_in_one_click() {
    let root = temp("empty-album");
    let path = vault_file(&root);
    let (config, ws) = workspace(&root);
    let (mut h, mut persist) = open(&config, &ws, &path);
    h.state_mut().library_mut().select_ids(&[]);
    run(
        &mut h,
        "library.collection.create",
        json!({ "name": "test" }),
    );
    settle(&mut h, &mut persist, 1.0);
    run(&mut h, "library.collection", json!({ "id": "test" }));
    settle(&mut h, &mut persist, 2.0);
    assert_eq!(kept_collection(&config, &ws).as_deref(), Some("test"));
    drop((h, persist));

    for lift in ["Show all photos", "Remove Album: test", "All photos"] {
        let (mut h, mut persist) = open(&config, &ws, &path);
        settle(&mut h, &mut persist, 3.0);
        assert!(grid(&h).is_empty(), "{lift}: the album holds no photo");
        h.get_by_label("Album: test");
        h.get_by_label("This album is empty");
        h.get_by_label(lift).click();
        settle(&mut h, &mut persist, 4.0);
        assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"], "{lift}");
        assert!(h.query_by_label("Album: test").is_none(), "{lift}");
        assert_eq!(h.state().library().collection(), None, "{lift}");
        drop((h, persist));
        // Opened on the album again for the next way out.
        let (mut h, mut persist) = open(&config, &ws, &path);
        run(&mut h, "library.collection", json!({ "id": "test" }));
        settle(&mut h, &mut persist, 5.0);
        drop((h, persist));
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// A workspace kept on an album that is no longer there still opens,
/// with the same hint and way out.
#[test]
fn a_workspace_on_a_missing_album_opens_with_the_hint() {
    let root = temp("missing-album");
    let path = vault_file(&root);
    let (config, ws) = workspace(&root);
    let (mut h, mut persist) = open(&config, &ws, &path);
    h.state_mut().library_mut().set_collection(Some("gone"));
    settle(&mut h, &mut persist, 1.0);
    assert!(grid(&h).is_empty());
    h.get_by_label("Album: gone");
    h.get_by_label("Show all photos").click();
    settle(&mut h, &mut persist, 2.0);
    assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"]);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The photos a gallery shows, by name.
fn gallery(h: &mut Harness<'static, Shell>, id: &str) -> Vec<String> {
    h.state_mut().library_mut().with_gallery(id, |library| {
        library
            .shown()
            .iter()
            .map(|id| library.entry(id).unwrap().name.clone())
            .collect()
    })
}

/// The Library window's home view (a Results instance), whose gallery
/// is the window's, once the window has opened it.
fn home(h: &Harness<'_, Shell>) -> String {
    h.state()
        .library_home_view()
        .expect("the Library window's home view is open")
}

/// Each Library view keeps its own scope (owner, 2026-11-15: the
/// active filters of the Library views are apart). A workspace written
/// before the views were apart, its album at the top of `library`,
/// scopes the main window's panel only; a folder chosen in the Library
/// window scopes its home view only.
#[test]
fn an_old_workspace_s_album_scopes_the_main_panel_only_and_the_window_keeps_its_own() {
    use helios_gui::library::MAIN_GALLERY;
    let root = temp("views-apart");
    let path = vault_file(&root);
    let (config, ws) = workspace(&root);
    let (mut h, mut persist) = open(&config, &ws, &path);
    h.state_mut().library_mut().select_ids(&[]);
    run(
        &mut h,
        "library.collection.create",
        json!({ "name": "test" }),
    );
    settle(&mut h, &mut persist, 1.0);
    run(&mut h, "library.collection", json!({ "id": "test" }));
    settle(&mut h, &mut persist, 2.0);
    // Chosen in the main panel: where a workspace has always kept it.
    assert_eq!(kept_collection(&config, &ws).as_deref(), Some("test"));
    drop((h, persist));

    let (mut h, mut persist) = open(&config, &ws, &path);
    settle(&mut h, &mut persist, 3.0);
    assert!(grid(&h).is_empty(), "the main panel opens on the album");

    // In the Library window (its search field clicked: the input is
    // there), a folder: the home view's scope.
    run(&mut h, "library.window", Value::Null);
    settle(&mut h, &mut persist, 4.0);
    let home = home(&h);
    assert_eq!(
        gallery(&mut h, &home),
        ["a.jpg", "b.jpg", "c.nef"],
        "the Library window shows every photo"
    );
    assert!(
        h.get_by_role_and_label(egui::accesskit::Role::Window, "Library")
            .query_by_label("Album: test")
            .is_none(),
        "not the window's"
    );
    h.get_by_role_and_label(egui::accesskit::Role::Window, "Library")
        .get_by_label("Search images")
        .click();
    h.settle();
    let folder = folder_of(&root, 3).display().to_string();
    run(&mut h, "library.folder", json!({ "path": folder }));
    settle(&mut h, &mut persist, 5.0);
    assert_eq!(gallery(&mut h, &home), ["c.nef"], "the window's folder");
    let kept = Files::new(&config, &ws)
        .load()
        .unwrap()
        .bundle
        .template
        .library
        .unwrap();
    assert_eq!(
        kept.collection.as_deref(),
        Some("test"),
        "the panel's stays"
    );
    assert_eq!(kept.folder, None, "the window's folder is not the panel's");
    h.state_mut().library_mut().with_gallery(MAIN_GALLERY, |l| {
        assert_eq!(l.collection().as_deref(), Some("test"));
        assert_eq!(l.folder(), None);
    });
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// A workspace written while the Library window drew a gallery of its
/// own kept that window's scope under `library.views.window`: the home
/// view the window opens with the first time takes it, and the entry
/// goes (the migration of the old Library window).
#[test]
fn an_old_library_window_s_scope_loads_into_its_home_view() {
    use helios_gui::library::OLD_WINDOW_GALLERY;
    let root = temp("old-window");
    let path = vault_file(&root);
    let (config, ws) = workspace(&root);
    let folder = folder_of(&root, 3).display().to_string();
    // As the Library window kept it before its home view.
    let mut state = Files::new(&config, &ws).load().unwrap();
    let mut library = state.bundle.template.library.clone().unwrap_or_default();
    library.views.insert(
        OLD_WINDOW_GALLERY.to_string(),
        helios_template::ViewDesc {
            folder: Some(folder.clone()),
            ..Default::default()
        },
    );
    state.bundle.template.library = Some(library);
    Files::new(&config, &ws).save(&state, false).unwrap();

    let (mut h, mut persist) = open(&config, &ws, &path);
    settle(&mut h, &mut persist, 1.0);
    run(&mut h, "library.window", Value::Null);
    settle(&mut h, &mut persist, 2.0);
    let home = home(&h);
    h.state_mut().library_mut().with_gallery(&home, |l| {
        assert_eq!(l.folder().as_deref(), Some(folder.as_str()));
    });
    assert_eq!(gallery(&mut h, &home), ["c.nef"], "its old folder");
    assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"], "the main panel's");
    let kept = Files::new(&config, &ws)
        .load()
        .unwrap()
        .bundle
        .template
        .library
        .unwrap_or_default();
    assert!(
        !kept.views.contains_key(OLD_WINDOW_GALLERY),
        "the old entry is the home view's now: {:?}",
        kept.views
    );
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The Library window's grid is a Results instance like any panel: moved
/// out of the window (into the main window's end side), it is still its
/// topology's core, and a folder chosen while it has the input scopes it.
#[test]
fn the_library_window_s_grid_answers_a_folder_after_it_moved_to_another_window() {
    use egui_pop::api::workbench::Change;
    use egui_pop::model::ids::PanelId;
    use egui_pop::model::panels::Area;
    let root = temp("home-moved");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    run(&mut h, "library.window", Value::Null);
    settle(&mut h, &mut persist, 1.0);
    let home = home(&h);
    let app = h.state().app().handle().clone();
    let id = PanelId::new(&home).unwrap();
    assert_eq!(
        app.layout()
            .window_place(&id)
            .map(|(w, a)| (w.to_string(), a)),
        Some(("library".to_string(), Area::Center)),
        "docked in the Library window's centre"
    );
    app.change_workbench(Change::Move(id.clone(), Area::EndSide));
    settle(&mut h, &mut persist, 2.0);
    assert_eq!(app.layout().area_of(&id), Some(Area::EndSide), "moved");
    // Still the core of the window's topology.
    let topologies = h.state().studio_topologies();
    let window = topologies["topologies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["home"] == "library")
        .expect("the Library window's topology");
    assert_eq!(window["core"], home.as_str());
    // A folder, while it has the input.
    h.state_mut().library_mut().activate(&home);
    let folder = folder_of(&root, 3).display().to_string();
    run(&mut h, "library.folder", json!({ "path": folder }));
    settle(&mut h, &mut persist, 3.0);
    assert_eq!(gallery(&mut h, &home), ["c.nef"], "the moved grid's folder");
    assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"], "the main panel's");
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The Library window (Window › Library) in a system window of its own,
/// its passes run as eframe runs a deferred window's, where the system
/// hides where windows are (Wayland): no position in their input.
struct LibraryWindow {
    viewport: egui::ViewportId,
    time: f64,
    /// The accessible names its last pass drew, with their rectangles.
    nodes: Vec<(String, egui::Rect)>,
}

impl LibraryWindow {
    /// Opens the Library window, the main window's own viewports real
    /// (not embedded), and runs its first passes.
    fn open(h: &mut Harness<'static, Shell>, persist: &mut Persist<SqliteStore>) -> Self {
        use helios_gui::shell::{LIBRARY_WINDOW, LIBRARY_WINDOW_COMMAND};
        h.ctx.set_embed_viewports(false);
        run(h, LIBRARY_WINDOW_COMMAND, Value::Null);
        settle(h, persist, 1.0);
        let viewport = h
            .state()
            .app()
            .handle()
            .window_viewport(&egui_pop::api::windows::WindowId::new(LIBRARY_WINDOW))
            .expect("the Library window is open");
        let mut w = Self {
            viewport,
            time: h.ctx.input(|i| i.time),
            nodes: Vec::new(),
        };
        for _ in 0..3 {
            w.pass(h, Vec::new());
            settle(h, persist, 1.0);
        }
        w
    }

    /// One pass of the window, given these input events.
    fn pass(&mut self, h: &Harness<'static, Shell>, events: Vec<egui::Event>) {
        use egui::{Pos2, RawInput, Rect, ViewportId, ViewportInfo};
        let cb = h.output().viewport_output[&self.viewport]
            .viewport_ui_cb
            .clone()
            .expect("the main window's last pass declared the Library window");
        self.time += 1.0 / 60.0;
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(1100.0, 750.0));
        let mut input = RawInput {
            viewport_id: self.viewport,
            screen_rect: Some(rect),
            time: Some(self.time),
            focused: true,
            events,
            ..Default::default()
        };
        input.viewports.insert(
            self.viewport,
            ViewportInfo {
                focused: Some(true),
                ..Default::default()
            },
        );
        input
            .viewports
            .insert(ViewportId::ROOT, ViewportInfo::default());
        let mut out = h.ctx.run_ui(input, |ui| cb(ui));
        out.textures_delta.clear();
        if let Some(update) = &out.platform_output.accesskit_update {
            self.nodes = update
                .nodes
                .iter()
                .filter_map(|(_, n)| {
                    let name = n.label().or_else(|| n.value())?.to_string();
                    let b = n.bounds()?;
                    Some((
                        name,
                        Rect::from_min_max(
                            Pos2::new(b.x0 as f32, b.y0 as f32),
                            Pos2::new(b.x1 as f32, b.y1 as f32),
                        ),
                    ))
                })
                .collect();
        }
    }

    /// The centre of the node its last pass drew named `name`, else of
    /// the first whose name contains it.
    fn at(&self, name: &str) -> egui::Pos2 {
        self.nodes
            .iter()
            .find(|(n, _)| n == name)
            .or_else(|| self.nodes.iter().find(|(n, _)| n.contains(name)))
            .unwrap_or_else(|| {
                let names: Vec<_> = self.nodes.iter().map(|(n, _)| n).collect();
                panic!("no {name:?} in the Library window: {names:?}")
            })
            .1
            .center()
    }

    /// A click of the hand at `name`, each step a pass of its own.
    fn click(
        &mut self,
        h: &mut Harness<'static, Shell>,
        persist: &mut Persist<SqliteStore>,
        name: &str,
    ) {
        let at = self.at(name);
        self.pass(h, vec![egui::Event::PointerMoved(at)]);
        for pressed in [true, false] {
            self.pass(
                h,
                vec![egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
        settle(h, persist, 1.0);
        self.pass(h, vec![egui::Event::PointerGone]);
    }
}

/// Drags from `from` in the main window out past its right edge, and
/// lets go there: the main window keeps the pointer while the button is
/// held, then the system gives it to the Library window, at `there` of
/// its points, which sees no release.
fn drag_into_window(
    h: &mut Harness<'static, Shell>,
    persist: &mut Persist<SqliteStore>,
    w: &mut LibraryWindow,
    from: egui::Pos2,
    there: impl Fn(&LibraryWindow) -> egui::Pos2,
) {
    let out = egui::pos2(1400.0, from.y);
    h.drag_at(from);
    h.settle();
    for i in 1..=8 {
        h.hover_at(from + (out - from) * (i as f32 / 8.0));
        h.settle();
    }
    h.drop_at(out);
    h.event(egui::Event::PointerGone);
    // One pass of the main window only: the drag waits a few for another
    // window to see the pointer.
    h.run_steps(1);
    let at = there(w);
    w.pass(h, vec![egui::Event::PointerMoved(at)]);
    w.pass(h, Vec::new());
    settle(h, persist, 2.0);
    w.pass(h, vec![egui::Event::PointerGone]);
    settle(h, persist, 3.0);
}

/// Photos dragged from the grid of the main window and let go over an
/// album of the Library window, where the system hides where windows are
/// (Wayland): they go in the album, once.
#[test]
fn photos_dragged_from_the_main_window_onto_an_album_of_the_library_window_go_in() {
    let root = temp("drag-windows");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    run(
        &mut h,
        "library.collection.create",
        json!({ "name": "Trip", "images": [id(3).hex()] }),
    );
    // The main window's selection, made before the Library window has
    // the input (each window's gallery has its own).
    h.state_mut()
        .library_mut()
        .select_ids(&[id(1).hex(), id(2).hex()]);
    settle(&mut h, &mut persist, 1.0);
    let mut w = LibraryWindow::open(&mut h, &mut persist);
    w.click(&mut h, &mut persist, "Albums");
    w.at("Trip, 1");
    let from = cell_at(&h, "a.jpg");
    drag_into_window(&mut h, &mut persist, &mut w, from, |w| w.at("Trip, 1"));
    assert_eq!(albums(&h), [("Trip".to_string(), 3)]);
    assert_eq!(
        steps(&h).last().map(String::as_str),
        Some("Add 2 photos to “Trip”")
    );
    w.pass(&h, Vec::new());
    w.at("Trip, 3");
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// A keyword branch dragged from the main window's Keywords section and
/// let go over a photo of the Library window's grid tags the photo.
#[test]
fn a_keyword_dragged_from_the_main_window_onto_a_photo_of_the_library_window_tags_it() {
    let root = temp("drag-keyword-windows");
    let path = vault_file(&root);
    {
        let mut store = SqliteStore::open(&path).unwrap();
        store
            .set_field(&id(1), "tags", Some(&json!(["sea"])))
            .unwrap();
    }
    let (mut h, mut persist) = window(&root, &path);
    h.get_by_label("Keywords").click();
    settle(&mut h, &mut persist, 1.0);
    let from = h.get_by_label("sea, 1").rect().center();
    let mut w = LibraryWindow::open(&mut h, &mut persist);
    w.at("c.nef");
    drag_into_window(&mut h, &mut persist, &mut w, from, |w| w.at("c.nef"));
    assert_eq!(tags_of(&persist, 3), json!(["sea"]));
    assert_eq!(
        tags_of(&persist, 2),
        Value::Null,
        "only the photo let go on"
    );
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The centre of the cell showing `name` inside the panel `panel`.
fn cell_in(h: &Harness<'_, Shell>, panel: &str, name: &str) -> egui::Pos2 {
    let area = h.state().target_rect(panel).unwrap();
    h.query_all_by(|n| {
        n.role() == egui::accesskit::Role::Button && n.label().is_some_and(|l| l.contains(name))
    })
    .map(|n| n.rect())
    .find(|r| area.contains_rect(*r))
    .unwrap_or_else(|| panic!("no cell {name} in {panel}"))
    .center()
}

/// The photos (ids) a quick collection holds, as the Library last read.
fn quick_holds(h: &Harness<'_, Shell>, quick: &str) -> Vec<String> {
    let mut held = h
        .state()
        .library()
        .quick_collection(quick)
        .map(|q| q.images.clone())
        .unwrap_or_default();
    held.sort();
    held
}

/// Quick-collection panels (#5255 S6c): two quick collections open in
/// panels of their own; a photo dragged from one to the other moves
/// (one step, undone), Ctrl copies, a photo dragged from a panel onto
/// Compare joins the comparison; the main view's cursor and selection
/// never move; a restart from the saved layout gives both panels back.
/// Each panel's tab is titled with its collection's name, and follows a
/// rename.
#[test]
fn quick_collection_panels_move_copy_and_feed_compare_and_come_back() {
    use helios_gui::library_views::{QUICK_OPEN_COMMAND, quick_views};
    let root = temp("quick-panels");
    let path = vault_file(&root);
    let (config, workspace) = workspace(&root);
    let (mut h, mut persist) = open(&config, &workspace, &path);
    let history = h.state().library_history();
    {
        let vault = persist.vault().clone();
        history.set_apply(Arc::new(move |changes, forward| {
            if forward {
                vault.replay(changes)
            } else {
                vault.revert(changes)
            }
        }));
    }
    let (a, b, c) = (id(1).hex(), id(2).hex(), id(3).hex());
    run(
        &mut h,
        "library.quick.create",
        json!({ "name": "Picks", "images": [a, b] }),
    );
    run(
        &mut h,
        "library.quick.create",
        json!({ "name": "Maybe", "images": [c] }),
    );
    settle(&mut h, &mut persist, 1.0);
    // The main view browsed to c.
    h.state_mut()
        .library_mut()
        .select_ids(std::slice::from_ref(&c));
    h.settle();
    let main = |h: &Harness<'_, Shell>| {
        h.state()
            .library_mut()
            .with_gallery(helios_gui::library::MAIN_GALLERY, |l| {
                (l.cursor(), l.selection())
            })
    };
    let browsing = main(&h);
    assert_eq!(browsing.0.as_deref(), Some(c.as_str()));

    // Compared: two photos, then the two quick collections in panels.
    run(&mut h, "library.compare", json!({ "images": [b, c] }));
    settle(&mut h, &mut persist, 2.0);
    run(
        &mut h,
        QUICK_OPEN_COMMAND,
        json!({ "id": "picks", "place": "start_side" }),
    );
    run(
        &mut h,
        QUICK_OPEN_COMMAND,
        json!({ "id": "maybe", "place": "end_side" }),
    );
    settle(&mut h, &mut persist, 3.0);
    let views = quick_views(h.state().app().handle());
    let [(picks, _), (maybe, _)] = &views[..] else {
        panic!("two quick panels: {views:?}");
    };
    let (picks, maybe) = (picks.clone(), maybe.clone());
    assert_eq!(
        views,
        vec![
            (picks.clone(), "picks".to_string()),
            (maybe.clone(), "maybe".to_string())
        ]
    );
    let shown = |h: &Harness<'_, Shell>, view: &str| {
        h.state()
            .library_mut()
            .with_gallery(view, |l| l.filter().text.clone())
    };
    assert_eq!(shown(&h, &picks), "collection:picks");
    assert_eq!(shown(&h, &maybe), "collection:maybe");
    // Each tab is titled with its collection's name, not "Results 2".
    let title = |h: &Harness<'_, Shell>, view: &str| {
        h.state().app().handle().describe_panel(view).unwrap().title
    };
    assert_eq!(title(&h, &picks), "Picks");
    assert_eq!(title(&h, &maybe), "Maybe");

    // a dragged from Picks to Maybe: it moves, one step.
    let to = h.state().target_rect(&maybe).unwrap().center();
    let from = cell_in(&h, &picks, "a.jpg");
    drag_onto(&mut h, from, to, |_| {});
    settle(&mut h, &mut persist, 4.0);
    assert_eq!(quick_holds(&h, "picks"), vec![b.clone()]);
    let mut both = vec![a.clone(), c.clone()];
    both.sort();
    assert_eq!(quick_holds(&h, "maybe"), both);
    assert_eq!(
        steps(&h).last().unwrap(),
        "Move 1 photos to the quick collection “Maybe”"
    );
    assert_eq!(main(&h), browsing, "the main view's cursor stays");
    // Undone: back where it was, in one step.
    let undone = history.undo(
        &egui_pop::api::history::Request::new(helios_gui::library_history::LIBRARY),
        &egui_pop::model::commands::Origin::User,
    );
    assert!(
        matches!(undone, egui_pop::api::history::Answer::Done(Ok(_))),
        "{undone:?}"
    );
    settle(&mut h, &mut persist, 5.0);
    let mut first = vec![a.clone(), b.clone()];
    first.sort();
    assert_eq!(quick_holds(&h, "picks"), first);
    assert_eq!(quick_holds(&h, "maybe"), vec![c.clone()]);

    // b dragged with Ctrl: copied, it stays in Picks too.
    let from = cell_in(&h, &picks, "b.jpg");
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::COMMAND));
    drag_onto(&mut h, from, to, |_| {});
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    settle(&mut h, &mut persist, 6.0);
    assert_eq!(quick_holds(&h, "picks"), first);
    let mut copied = vec![b.clone(), c.clone()];
    copied.sort();
    assert_eq!(quick_holds(&h, "maybe"), copied);
    assert_eq!(main(&h), browsing, "the main view's cursor stays");

    // a dragged from Picks onto Compare: it joins the comparison.
    let compare = h
        .state()
        .target_rect("helios.library.compare")
        .unwrap()
        .center();
    let from = cell_in(&h, &picks, "a.jpg");
    drag_onto(&mut h, from, compare, |_| {});
    settle(&mut h, &mut persist, 7.0);
    let mut compared = h
        .state_mut()
        .run("compare.active", json!({}), Origin::User)
        .unwrap();
    if compared == json!({ "queued": true }) {
        h.settle();
        compared = h
            .state()
            .history()
            .into_iter()
            .rev()
            .find(|r| r.id == "compare.active")
            .expect("compare.active ran")
            .result
            .unwrap();
    }
    let photos: Vec<&str> = compared["images"]
        .as_array()
        .unwrap_or_else(|| panic!("{compared}"))
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(photos.contains(&a.as_str()), "{compared}");
    assert_eq!(main(&h), browsing, "the main view's cursor stays");

    // A restart from the layout as saved: both panels come back, each on
    // its quick collection.
    let saved = h.state().app().handle().layout().to_json();
    drop((h, persist));
    let (mut h, mut persist) = open(&config, &workspace, &path);
    h.state_mut()
        .set_layout(egui_pop::model::layout::Layout::from_json(&saved).unwrap());
    settle(&mut h, &mut persist, 8.0);
    assert_eq!(
        quick_views(h.state().app().handle()),
        vec![
            (picks.clone(), "picks".into()),
            (maybe.clone(), "maybe".into())
        ]
    );
    assert_eq!(shown(&h, &picks), "collection:picks");
    assert_eq!(shown(&h, &maybe), "collection:maybe");
    assert_eq!(
        title(&h, &picks),
        "Picks",
        "the title comes back with the layout"
    );
    // Renamed: its panel's tab follows.
    run(
        &mut h,
        "library.quick.rename",
        json!({ "id": "maybe", "name": "Perhaps" }),
    );
    settle(&mut h, &mut persist, 9.0);
    assert_eq!(title(&h, &maybe), "Perhaps");
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The filter the library registry publishes, as the bus's
/// `library.filter` step left it.
fn published_filter(h: &Harness<'_, Shell>) -> String {
    let libraries = h
        .state()
        .app()
        .handle()
        .service(&egui_pop::views::library::plugin::LIBRARIES)
        .expect("the library plugin");
    libraries.describe()["libraries"][helios_gui::library::LIBRARY]["filter"]["text"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// The search field's suggestions and chips (`docs/design/library-search.md`,
/// G4): typing `ca` offers the `camera:` key, Down and Enter take it; a key
/// term typed in full becomes a chip in words, its rule in the filter;
/// Escape closes the list first, the chips kept; Backspace twice in the
/// empty field removes the chip and the rule.
#[test]
fn the_search_suggests_keys_and_shows_its_rules_as_chips() {
    let root = temp("chips");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    let type_in = |h: &mut Harness<'static, Shell>, text: &str| {
        h.input_mut().events.push(egui::Event::Text(text.into()));
        h.run();
        h.run();
    };
    h.get_by_label("Search images").click();
    h.run();

    // `ca`: the camera key offered, in a list named "Suggestions".
    type_in(&mut h, "ca");
    h.get_by_label("Suggestions");
    h.get_by_label("Camera — camera:");
    h.key_press(Key::ArrowDown);
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert!(h.query_by_label("Suggestions").is_none(), "taken: closed");

    // Its value and a space: the term is a chip, the rule filters.
    type_in(&mut h, "R5 ");
    settle(&mut h, &mut persist, 2.0);
    h.get_by_label("camera is R5");
    assert_eq!(h.state().library().filter().text, "camera:R5");
    assert_eq!(grid(&h), ["c.nef"]);

    // Escape closes the list first, the text and the chip kept.
    type_in(&mut h, "ca");
    h.get_by_label("Suggestions");
    h.key_press(Key::Escape);
    h.run();
    assert!(h.query_by_label("Suggestions").is_none());
    h.get_by_label("camera is R5");
    assert_eq!(h.state().library().filter().text, "camera:R5 ca");
    // The bus's `library.filter` saw the whole search, the chip's rule
    // included, as its registry publishes it.
    assert_eq!(published_filter(&h), "camera:R5 ca");
    assert!(
        h.get_by_label("Search images").is_focused(),
        "the list closed, the field keeps the keyboard"
    );

    // Escape again clears the words typed, the field still focused; a
    // third leaves the field.
    h.key_press(Key::Escape);
    h.run();
    settle(&mut h, &mut persist, 3.0);
    assert_eq!(h.state().library().filter().text, "camera:R5");
    assert_eq!(published_filter(&h), "camera:R5");
    assert!(
        h.get_by_label("Search images").is_focused(),
        "cleared, kept"
    );
    h.key_press(Key::Escape);
    h.run();
    assert!(!h.get_by_label("Search images").is_focused(), "left");
    h.get_by_label("camera is R5");
    h.get_by_label("Search images").click();
    h.run();

    // Backspace in the empty field selects the chip, again removes it
    // and its rule.
    h.key_press(Key::Backspace);
    h.run();
    h.get_by_label("camera is R5");
    h.key_press(Key::Backspace);
    settle(&mut h, &mut persist, 4.0);
    assert!(h.query_by_label("camera is R5").is_none());
    assert!(h.state().library().filter().text.is_empty());
    assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"]);

    // A chip again, then a filter set by the bus's command: its whole
    // text is typed, the chips dropped.
    type_in(&mut h, "camera:R5 ");
    settle(&mut h, &mut persist, 5.0);
    h.get_by_label("camera is R5");
    run(
        &mut h,
        "library.filter",
        json!({ "library": helios_gui::library::LIBRARY, "filter": { "text": "camera:\"Z 8\"" } }),
    );
    settle(&mut h, &mut persist, 6.0);
    assert!(h.query_by_label("camera is R5").is_none());
    assert_eq!(h.state().library().filter().text, "camera:\"Z 8\"");
    assert_eq!(grid(&h), ["a.jpg", "b.jpg"]);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// A tag holding a space, typed quoted in the search field
/// (`tag:"New York"`), is one tag: the grid shows its photo only, not
/// the one tagged `York`; the filter in force is written back with its
/// quotes (`Filter::to_text`, as the recent filters keep it) and reads
/// back as the same filter (`Filter::parse`).
#[test]
fn a_quoted_tag_typed_in_the_search_is_one_tag_and_reads_back_whole() {
    let root = temp("quoted-tag");
    let path = vault_file(&root);
    {
        let mut store = SqliteStore::open(&path).unwrap();
        store
            .set_field(&id(1), "tags", Some(&json!(["New York"])))
            .unwrap();
        store
            .set_field(&id(2), "tags", Some(&json!(["York"])))
            .unwrap();
    }
    let (mut h, mut persist) = window(&root, &path);
    h.get_by_label("Search images").click();
    h.run();
    h.input_mut()
        .events
        .push(egui::Event::Text("tag:\"New York\" ".into()));
    h.run();
    h.run();
    settle(&mut h, &mut persist, 2.0);
    assert_eq!(grid(&h), ["a.jpg"]);

    let in_force = answer(&mut h, "library.filter.recent", json!({}))["in_force"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(in_force, "tag:\"New York\"");
    let in_the_field = h.state().library().filter().clone();
    assert_eq!(Filter::parse(&in_force).to_text(), in_the_field.to_text());

    // Applied again from its text, the same photo.
    filter(&mut h, &mut persist, &in_force);
    assert_eq!(grid(&h), ["a.jpg"]);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The search's Advanced rows (`docs/design/library-search.md`, G5): open,
/// a chip's rule shows as a row; a row's value changed rewrites the
/// search's text, its chip and the results; a row added is a rule more;
/// a term typed in the field is a row more; closed, the rules stay.
#[test]
fn the_advanced_rows_edit_the_search_both_ways() {
    let root = temp("advanced");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    let type_in = |h: &mut Harness<'static, Shell>, text: &str| {
        h.input_mut().events.push(egui::Event::Text(text.into()));
        h.run();
        h.run();
    };
    let values = |h: &Harness<'static, Shell>| -> Vec<String> {
        h.query_all_by_label("Value")
            .map(|n| n.accesskit_node().value().unwrap_or_default())
            .collect()
    };
    h.get_by_label("Search images").click();
    h.run();
    type_in(&mut h, "camera:R5 ");
    settle(&mut h, &mut persist, 1.0);
    h.get_by_label("camera is R5");
    assert_eq!(grid(&h), ["c.nef"]);

    // Open: the chip's rule is a row.
    h.get_by_label("Advanced").click();
    h.run();
    h.run();
    assert_eq!(values(&h), ["R5"]);

    // Its value typed anew: the text, the chip and the results follow.
    h.get_by_label("Value").focus();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run();
    h.get_by_label("Value").type_text("Z 8");
    h.run_steps(3);
    settle(&mut h, &mut persist, 2.0);
    assert_eq!(h.state().library().filter().text, "camera:\"Z 8\"");
    h.get_by_label("camera is Z 8");
    assert_eq!(grid(&h), ["a.jpg", "b.jpg"]);
    assert_eq!(values(&h), ["Z 8"]);

    // A row added: a rule more (at least one star), the search's text too.
    h.get_by_label("+ Condition").click();
    settle(&mut h, &mut persist, 3.0);
    let text = h.state().library().filter().text.clone();
    assert!(text.starts_with("camera:\"Z 8\" rating"), "{text}");
    assert_eq!(grid(&h), ["a.jpg", "b.jpg"]);
    assert_eq!(values(&h).len(), 2);

    // A term typed in the field: a row more.
    h.get_by_label("Search images").focus();
    h.run_steps(2);
    type_in(&mut h, "type:jpg ");
    settle(&mut h, &mut persist, 4.0);
    assert_eq!(values(&h).len(), 3, "{:?}", values(&h));

    // Closed: no rows, the rules kept.
    h.get_by_label("Advanced").click();
    settle(&mut h, &mut persist, 5.0);
    assert!(h.query_by_label("+ Condition").is_none());
    assert!(values(&h).is_empty());
    let kept = h.state().library().filter().text.clone();
    assert!(
        kept.contains("rating") && kept.contains("type:jpg"),
        "{kept}"
    );
    h.get_by_label("camera is Z 8");
    assert_eq!(grid(&h), ["a.jpg", "b.jpg"]);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// G5 part 2 (`docs/design/library-search.md`, sections 3 and 5): a tree
/// the chips cannot draw flat is one "rules (n)" chip; Ctrl+Shift+F opens
/// the Advanced rows, the first row's field focused, and closes them; a
/// filter an agent sets shows in the rows.
#[test]
fn the_advanced_rows_open_by_key_and_follow_agents() {
    let root = temp("advanced-keys");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    let values = |h: &Harness<'static, Shell>| -> Vec<String> {
        h.query_all_by_label("Value")
            .map(|n| n.accesskit_node().value().unwrap_or_default())
            .collect()
    };

    // An any across keys: one chip that counts its rules.
    h.get_by_label("Search images").click();
    h.run();
    h.input_mut()
        .events
        .push(egui::Event::Text("(camera:R5 OR type:jpg) ".into()));
    h.run();
    h.run();
    settle(&mut h, &mut persist, 2.0);
    h.get_by_label("rules (2)");
    assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"]);

    // Ctrl+Shift+F in the grid: the rows open, the first row's field
    // takes the keyboard; again, they close and the rules stay.
    run(&mut h, "helios.vault.focus", json!(null));
    h.settle();
    let ctrl_shift = egui::Modifiers::CTRL | egui::Modifiers::SHIFT;
    h.key_press_modifiers(ctrl_shift, Key::F);
    h.run();
    h.run();
    assert!(h.query_all_by_label("+ Condition").count() > 0, "rows open");
    let first = h.query_all_by_label("Field").next().expect("a row");
    assert!(first.is_focused(), "the first row's field focused");
    // Back in the grid (a row's box keeps the keys while focused).
    run(&mut h, "helios.vault.focus", json!(null));
    h.settle();
    h.key_press_modifiers(ctrl_shift, Key::F);
    h.run();
    h.run();
    assert_eq!(
        h.query_all_by_label("+ Condition").count(),
        0,
        "rows closed"
    );
    h.get_by_label("rules (2)");

    // An agent opens the rows and sets the search: the rows follow.
    run(&mut h, "library.filter.advanced", json!({ "open": true }));
    run(
        &mut h,
        "library.filter.apply",
        json!({ "query": "camera:\"Z 8\"" }),
    );
    settle(&mut h, &mut persist, 3.0);
    assert_eq!(values(&h), ["Z 8"]);
    assert_eq!(grid(&h), ["a.jpg", "b.jpg"]);

    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The explorer's switch (#5593 V2): one mode at a time, the virtual
/// Folders first; each mode shows its tree, and the mode chosen stays.
#[test]
fn the_explorer_shows_one_mode_at_a_time_and_keeps_the_one_chosen() {
    use helios_gui::library::explorer::Explorer;
    let root = temp("explorer-modes");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    for mode in [
        "Folders", "Physical", "Albums", "Keywords", "Dates", "Imports",
    ] {
        let _ = h.get_by_label(mode);
    }
    assert_eq!(h.state().library().explorer(), Explorer::Folders);
    settle(&mut h, &mut persist, 1.0);
    h.get_by_label("No folder yet");
    assert!(h.query_by_label("New album…").is_none(), "one mode only");

    h.get_by_label("Physical").click();
    settle(&mut h, &mut persist, 2.0);
    h.get_by_label("Other folders, 3");
    h.get_by_label("Albums").click();
    settle(&mut h, &mut persist, 3.0);
    h.get_by_label("New album…");
    assert!(h.query_by_label("Other folders, 3").is_none());
    h.get_by_label("Keywords").click();
    settle(&mut h, &mut persist, 4.0);
    h.get_by_label("No keyword yet: write levels with | (Animals|Dog)");
    h.get_by_label("Imports").click();
    settle(&mut h, &mut persist, 5.0);
    h.get_by_label("No import yet");

    // Dates: the photos' capture days, a year holding its months.
    h.get_by_label("Dates").click();
    settle(&mut h, &mut persist, 6.0);
    let days: Vec<String> = {
        let library = h.state().library();
        library
            .shown()
            .iter()
            .filter_map(|id| library.entry(id).unwrap().day.clone())
            .collect()
    };
    let year = &days[0][..4];
    h.get_by_label(&format!("{year}, 3"));
    // A click scopes the grid to the year; again, to everything.
    h.get_by_label(&format!("{year}, 3")).click();
    settle(&mut h, &mut persist, 7.0);
    assert_eq!(h.state().library().date().as_deref(), Some(year));
    assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"]);
    h.get_by_label(&format!("{year}, 3")).click();
    settle(&mut h, &mut persist, 8.0);
    assert_eq!(h.state().library().date(), None);

    // The mode stays over frames, and goes with the view's state.
    settle(&mut h, &mut persist, 9.0);
    assert_eq!(h.state().library().explorer(), Explorer::Dates);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The Folders mode (#5593 V2): the virtual tree with its recursive
/// counts; a click browses a folder and those below it.
#[test]
fn a_virtual_folder_clicked_browses_it_and_the_folders_below() {
    use helios_library::vfolders;
    let root = temp("explorer-vfolders");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    let run = |command: &str, args: Value| {
        vfolders::run(persist.vault(), command, &args).unwrap();
    };
    run(vfolders::CREATE, json!({ "name": "Japan" }));
    run(
        vfolders::CREATE,
        json!({ "parent": "Japan", "name": "Kyoto" }),
    );
    run(vfolders::CREATE, json!({ "name": "Best" }));
    run(
        vfolders::ADD,
        json!({ "folder": "Japan", "images": [id(1).hex()] }),
    );
    run(
        vfolders::ADD,
        json!({ "folder": "Japan/Kyoto", "images": [id(3).hex()] }),
    );
    h.state_mut().library_mut().forget_vfolders();
    settle(&mut h, &mut persist, 1.0);
    h.get_by_label("Japan, 2");
    h.get_by_label("Best, 0");
    // Right opens a folder: its folders below.
    h.get_by_label("Japan, 2").focus();
    h.key_press(Key::ArrowRight);
    settle(&mut h, &mut persist, 2.0);
    h.get_by_label("Kyoto, 1");

    h.get_by_label("Japan, 2").click();
    settle(&mut h, &mut persist, 3.0);
    assert_eq!(h.state().library().vfolder().as_deref(), Some("Japan"));
    assert_eq!(grid(&h), ["a.jpg", "c.nef"], "recursive by default");
    h.get_by_label("Kyoto, 1").click();
    settle(&mut h, &mut persist, 4.0);
    assert_eq!(grid(&h), ["c.nef"]);
    h.get_by_label("Kyoto, 1").click();
    settle(&mut h, &mut persist, 5.0);
    assert_eq!(h.state().library().vfolder(), None);
    assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"]);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The window's `library.vfolder.*` commands, run through the node as in
/// the application, their steps undone through it.
fn with_vfolder_commands(h: &mut Harness<'static, Shell>, persist: &Persist<SqliteStore>) {
    let history = h.state().library_history();
    history.set_apply(persist.history_apply());
    helios_gui::library_vfolders::register(h.state_mut(), Some(persist.node().clone()), history)
        .unwrap();
}

/// Walks the Library's history one step back (`redo`: forward), as
/// Ctrl+Z does, and waits for it to land.
fn walk(h: &mut Harness<'static, Shell>, persist: &mut Persist<SqliteStore>, redo: bool, at: f64) {
    let history = h.state().library_history();
    let request = egui_pop::api::history::Request::new(helios_gui::library_history::LIBRARY);
    let origin = egui_pop::model::commands::Origin::User;
    let walked = if redo {
        history.redo(&request, &origin)
    } else {
        history.undo(&request, &origin)
    };
    assert!(
        !matches!(walked, egui_pop::api::history::Answer::Done(Err(_))),
        "{walked:?}"
    );
    assert!(history.wait_idle(std::time::Duration::from_secs(10)));
    settle(h, persist, at);
}

/// The virtual folders' paths, as the explorer last read them.
fn vfolder_paths(h: &Harness<'_, Shell>) -> Vec<String> {
    h.state()
        .library()
        .vfolder_rows()
        .unwrap_or_default()
        .iter()
        .map(|r| r.path.clone())
        .collect()
}

#[test]
fn a_virtual_folder_whose_photos_are_all_offline_is_greyed_with_its_reason() {
    use helios_library::vfolders;
    let root = temp("vfolders-offline");
    let card = root.join("card").join("DCIM");
    // The third photo on a card not plugged in.
    let path = vault_with(&root, |n, name| {
        let (volume, dir, presence) = if n == 3 {
            ("uuid:card", card.clone(), Presence::Offline)
        } else {
            ("uuid:disk", root.join("photos"), Presence::Present)
        };
        Location {
            volume: Some(VolumeId(volume.into())),
            rel_path: Some(PathBuf::from(name)),
            presence,
            ..Location::seen(dir.join(name), 10, 1, 1)
        }
    });
    let (mut h, mut persist) = window(&root, &path);
    let run = |command: &str, args: Value| {
        vfolders::run(persist.vault(), command, &args).unwrap();
    };
    for name in ["Trip", "Mixed", "Empty"] {
        run(vfolders::CREATE, json!({ "name": name }));
    }
    run(vfolders::CREATE, json!({ "parent": "Trip", "name": "Day" }));
    run(
        vfolders::ADD,
        json!({ "folder": "Trip/Day", "images": [id(3).hex()] }),
    );
    run(
        vfolders::ADD,
        json!({ "folder": "Mixed", "images": [id(1).hex(), id(3).hex()] }),
    );
    h.state_mut().library_mut().forget_vfolders();
    settle(&mut h, &mut persist, 1.0);
    let said = |h: &Harness<'_, Shell>, label: &str| {
        h.get_by_label(label)
            .accesskit_node()
            .description()
            .unwrap_or_default()
    };
    // Its photos all offline, the folders below it included: greyed, said
    // unavailable, then its tip, the reason (egui-pop 0.25 says a dimmed
    // row's tip after "Unavailable"); its symbol the plugs (a disk).
    // Trip holds Day alone and no photo of its own: one compacted row.
    assert_eq!(
        said(&h, "Trip / Day, 1"),
        "Unavailable, On uuid:card, unplugged"
    );
    // A folder not greyed is described by its tip, its absolute path from
    // the root, `/` (egui-pop's
    // places panel describes a row by its tip when it is not dimmed):
    // one photo at hand is enough, and an empty folder is not greyed.
    assert_eq!(said(&h, "Mixed, 2"), "/Mixed", "one photo at hand");
    assert_eq!(
        said(&h, "Empty, 0"),
        "/Empty",
        "an empty folder is not greyed"
    );
    let absences = h.state().library().vfolder_absences();
    let trip = h
        .state()
        .library()
        .vfolder_rows()
        .unwrap()
        .iter()
        .find(|r| r.path == "Trip")
        .unwrap()
        .id;
    let a = &absences[&trip];
    assert!(matches!(
        a.absence,
        helios_node_core::photo_access::Reason::VolumeUnplugged { .. }
    ));
    assert_eq!(a.absence.icon(), "phosphor:plugs");
    assert_eq!(a.reason.english, "On uuid:card, unplugged");
    assert_eq!(absences.len(), 2, "Trip and Trip/Day: {absences:?}");
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_explorer_mode_is_switched_by_its_command_an_unknown_one_refused() {
    let root = temp("explorer-command");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    // Run at the frame, as the shell's other window commands: queued, the
    // mode shown unchanged without `mode` (what it answers is the unit
    // test's, `the_explorer_command_switches_the_mode_says_it_…`).
    run(&mut h, "library.explorer", json!({}));
    settle(&mut h, &mut persist, 0.5);
    assert_eq!(
        h.state().library().explorer(),
        helios_gui::library::explorer::Explorer::Folders
    );
    run(&mut h, "library.explorer", json!({ "mode": "keywords" }));
    settle(&mut h, &mut persist, 1.0);
    assert_eq!(
        h.state().library().explorer(),
        helios_gui::library::explorer::Explorer::Keywords
    );
    // The panel shows the mode: the Keywords' line (no keyword yet).
    h.get_by_label("No keyword yet: write levels with | (Animals|Dog)");
    let refused = h.state_mut().run(
        "library.explorer",
        json!({ "mode": "nowhere" }),
        Origin::User,
    );
    // Refused at once, the mode unchanged even after the frame.
    assert!(refused.is_err(), "{refused:?}");
    settle(&mut h, &mut persist, 2.0);
    assert_eq!(
        h.state().library().explorer(),
        helios_gui::library::explorer::Explorer::Keywords
    );
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_virtual_folders_are_read_again_after_an_undo_or_a_redo() {
    let root = temp("vfolders-undo");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    with_vfolder_commands(&mut h, &persist);
    settle(&mut h, &mut persist, 1.0);
    run(&mut h, "library.vfolder.create", json!({ "name": "Trips" }));
    settle(&mut h, &mut persist, 2.0);
    h.get_by_label("Trips, 0");
    walk(&mut h, &mut persist, false, 3.0);
    assert!(h.query_by_label("Trips, 0").is_none(), "undone: gone");
    assert!(!vfolder_paths(&h).contains(&"Trips".to_string()));
    walk(&mut h, &mut persist, true, 4.0);
    h.get_by_label("Trips, 0");
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn photos_and_folders_dropped_onto_a_virtual_folder_go_in_a_folder_not_into_itself() {
    let root = temp("vfolders-drop");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    with_vfolder_commands(&mut h, &persist);
    for args in [
        json!({ "name": "Japan" }),
        json!({ "parent": "Japan", "name": "Kyoto" }),
        // A second folder in Japan keeps it a row of its own: one holding
        // a single folder is compacted with it ("Japan / Kyoto").
        json!({ "parent": "Japan", "name": "Osaka" }),
        json!({ "name": "Best" }),
    ] {
        run(&mut h, "library.vfolder.create", args);
    }
    settle(&mut h, &mut persist, 1.0);
    let row = |h: &Harness<'_, Shell>, label: &str| h.get_by_label(label).rect().center();

    // Two photos dragged onto a folder: linked to it, one step.
    h.state_mut()
        .library_mut()
        .select_ids(&[id(1).hex(), id(2).hex()]);
    settle(&mut h, &mut persist, 2.0);
    let before = steps(&h).len();
    let (from, to) = (cell_at(&h, "a.jpg"), row(&h, "Japan, 0"));
    drag_onto(&mut h, from, to, |h| {
        assert_eq!(
            h.state().library().drop_hover(),
            Some((helios_gui::library::DropOn::VFolder("Japan".into()), true))
        );
        assert_eq!(
            egui_pop::api::bus::drag::shown(&h.ctx)
                .and_then(|s| s.hint)
                .as_deref(),
            Some("Add 2 photos")
        );
    });
    settle(&mut h, &mut persist, 3.0);
    h.get_by_label("Japan, 2");
    let s = steps(&h);
    assert_eq!(s.len(), before + 1, "{s:?}");
    assert_eq!(s.last().unwrap(), "Add photos to the folder “Japan”");

    // A folder dragged onto one of the folders it holds: refused, the
    // reason beside the pointer, nothing changed.
    let before = steps(&h).len();
    h.get_by_label("Japan, 2").focus();
    h.key_press(Key::ArrowRight);
    settle(&mut h, &mut persist, 4.0);
    let (from, to) = (row(&h, "Japan, 2"), row(&h, "Kyoto, 0"));
    drag_onto(&mut h, from, to, |h| {
        assert_eq!(
            egui_pop::api::bus::drag::shown(&h.ctx)
                .and_then(|s| s.hint)
                .as_deref(),
            Some("Not here: a folder cannot go into itself or a folder it holds")
        );
    });
    settle(&mut h, &mut persist, 5.0);
    assert_eq!(steps(&h).len(), before, "nothing done");
    assert!(vfolder_paths(&h).contains(&"Japan/Kyoto".to_string()));

    // Dragged onto another folder: it moves below it, one step.
    let (from, to) = (row(&h, "Best, 0"), row(&h, "Kyoto, 0"));
    drag_onto(&mut h, from, to, |h| {
        assert_eq!(
            egui_pop::api::bus::drag::shown(&h.ctx)
                .and_then(|s| s.hint)
                .as_deref(),
            Some("Move “Best” here")
        );
    });
    settle(&mut h, &mut persist, 6.0);
    assert!(
        vfolder_paths(&h).contains(&"Japan/Kyoto/Best".to_string()),
        "{:?}",
        vfolder_paths(&h)
    );
    let s = steps(&h);
    assert_eq!(s.len(), before + 1, "{s:?}");
    assert_eq!(s.last().unwrap(), "Move the folder “Best”");
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The panel a layout docks `panel` in.
fn area(h: &Harness<'_, Shell>, panel: &str) -> Option<egui_pop::model::panels::Area> {
    h.state()
        .layout()
        .area_of(&egui_pop::model::ids::PanelId::new(panel).unwrap())
}

/// The Library opens as a file commander: Explore (its mode switch and
/// tree) on the start side, the grid the whole centre, the Details of
/// the current photo on the end side, each seen through AccessKit where
/// its area lies.
#[test]
fn the_library_opens_as_a_commander_explore_grid_and_details() {
    use egui_pop::model::panels::Area;
    let root = temp("commander");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    settle(&mut h, &mut persist, 1.0);
    assert_eq!(area(&h, "helios.library.explore"), Some(Area::StartSide));
    assert_eq!(area(&h, "helios.filters"), Some(Area::StartSide));
    assert_eq!(area(&h, "helios.vault"), Some(Area::Center));
    assert_eq!(area(&h, "helios.library.details"), Some(Area::EndSide));
    assert_eq!(area(&h, "helios.stacks"), Some(Area::EndSide));
    // Explore's switch, left of the grid.
    let switch = h.get_by_label("Folders");
    let explore_x = switch.rect().max.x;
    let grid_x = h.get_by_label("a.jpg").rect().min.x;
    assert!(explore_x < grid_x, "{explore_x} < {grid_x}");
    // The Details, right of the grid: nothing current yet.
    let details = h.get_by_label("No image under the cursor").rect().min.x;
    assert!(grid_x < details, "{grid_x} < {details}");
    // The Filters keep the search only: the sources are Explore's.
    assert!(h.query_by_label("Sources").is_none());
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// A click in Explore's tree scopes the grid through the bus
/// (`library.browse`, as an agent scopes it): the Dates mode, a year.
#[test]
fn the_explore_mode_switch_and_a_click_scope_the_grid_through_the_bus() {
    let root = temp("commander-scope");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    h.get_by_label("Dates").click();
    settle(&mut h, &mut persist, 1.0);
    assert_eq!(
        h.state().library().explorer(),
        helios_gui::library::explorer::Explorer::Dates
    );
    let day = {
        let library = h.state().library();
        library.entry(&id(1).hex()).unwrap().day.clone().unwrap()
    };
    let year = &day[..4];
    h.get_by_label(&format!("{year}, 3")).click();
    settle(&mut h, &mut persist, 2.0);
    assert_eq!(h.state().library().date().as_deref(), Some(year));
    // The same scope asked by the command, and dropped by it.
    let said = h
        .state_mut()
        .run("library.browse", json!({}), Origin::User)
        .unwrap();
    settle(&mut h, &mut persist, 3.0);
    let _ = said;
    run(&mut h, "library.browse", json!({ "date": "1970-01" }));
    settle(&mut h, &mut persist, 4.0);
    assert_eq!(h.state().library().date().as_deref(), Some("1970-01"));
    run(&mut h, "library.browse", json!({ "date": null }));
    settle(&mut h, &mut persist, 5.0);
    assert_eq!(h.state().library().date(), None);
    assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"]);
    // A value of another kind is refused at once.
    assert!(
        h.state_mut()
            .run("library.browse", json!({ "vfolder": 3 }), Origin::User)
            .is_err()
    );
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// Details follow the photo under the cursor: a thumbnail clicked shows
/// its name in the Details panel, another clicked replaces it.
#[test]
fn the_details_follow_the_cursor() {
    let root = temp("commander-details");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    settle(&mut h, &mut persist, 1.0);
    let details = h.state().target_rect("helios.library.details").unwrap();
    let in_details = |h: &Harness<'_, Shell>, label: &str| {
        h.query_all_by_label(label)
            .any(|n| details.contains(n.rect().center()))
    };
    h.get_by_label("No image under the cursor");
    assert!(!in_details(&h, "a.jpg"));
    h.get_by_label("a.jpg").click();
    settle(&mut h, &mut persist, 2.0);
    assert!(h.query_by_label("No image under the cursor").is_none());
    assert!(in_details(&h, "a.jpg"), "a.jpg in the Details");
    h.query_all_by_label("b.jpg")
        .find(|n| !details.contains(n.rect().center()))
        .unwrap()
        .click();
    settle(&mut h, &mut persist, 3.0);
    assert!(in_details(&h, "b.jpg"), "b.jpg in the Details");
    assert!(!in_details(&h, "a.jpg"), "a.jpg left them");
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The Folders mode: the tree hangs under the root, `/`, and a folder's
/// tip (its AccessKit description) is its absolute path.
#[test]
fn the_folders_hang_under_the_root_and_their_path_starts_with_a_slash() {
    use helios_library::vfolders;
    let root = temp("commander-root");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    let run_v = |command: &str, args: Value| {
        vfolders::run(persist.vault(), command, &args).unwrap();
    };
    run_v(vfolders::CREATE, json!({ "name": "Japan" }));
    run_v(
        vfolders::ADD,
        json!({ "folder": "Japan", "images": [id(1).hex()] }),
    );
    h.state_mut().library_mut().forget_vfolders();
    settle(&mut h, &mut persist, 1.0);
    h.get_by_label("/, 3");
    let japan = h.get_by_label("Japan, 1");
    assert_eq!(
        japan.accesskit_node().description().unwrap_or_default(),
        "/Japan"
    );
    japan.click();
    settle(&mut h, &mut persist, 2.0);
    assert_eq!(h.state().library().vfolder().as_deref(), Some("Japan"));
    assert_eq!(grid(&h), ["a.jpg"]);
    // The root: every photo again.
    h.get_by_label("/, 3").click();
    settle(&mut h, &mut persist, 3.0);
    assert_eq!(h.state().library().vfolder(), None);
    assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"]);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// The commander's panels are workbench panels: the details moved to the
/// start side stay there when the user leaves the Library and comes back,
/// and once saved and opened again. A library layout saved before them
/// keeps its own arrangement, Explore and the Photo details joining it as
/// panels declared since: its Filters only filter.
#[test]
fn the_commander_layout_is_kept_and_an_older_one_gains_explore_and_the_details() {
    use egui_pop::model::ids::PanelId;
    use egui_pop::model::layout::Node;
    use egui_pop::model::panels::Area;
    let root = temp("commander-kept");
    let path = vault_file(&root);
    let (config, workspace) = workspace(&root);
    let (mut h, mut persist) = open(&config, &workspace, &path);
    run(
        &mut h,
        "helios.library.details.moveTo",
        json!({ "area": "start_side" }),
    );
    settle(&mut h, &mut persist, 1.0);
    assert_eq!(area(&h, "helios.library.details"), Some(Area::StartSide));
    run(&mut h, "nav.back", Value::Null);
    run(&mut h, "view.library", Value::Null);
    settle(&mut h, &mut persist, 2.0);
    assert_eq!(area(&h, "helios.library.details"), Some(Area::StartSide));
    // Saved with the workspace's layout (as the window does when it
    // closes), then read again.
    h.state_mut().switch_workspace(&workspace).unwrap();
    drop((h, persist));

    let (mut h, mut persist) = open(&config, &workspace, &path);
    settle(&mut h, &mut persist, 3.0);
    assert_eq!(
        area(&h, "helios.library.details"),
        Some(Area::StartSide),
        "kept over a restart"
    );

    // A library layout written before the commander: no Explore, no
    // Details, not even hidden.
    let id = |p: &str| PanelId::new(p).unwrap();
    let shown = ["helios.filters", "helios.vault", "helios.stacks"];
    let old = egui_pop::model::layout::Layout {
        areas: vec![
            (Area::StartSide, Node::tab(id("helios.filters"))),
            (Area::Center, Node::tab(id("helios.vault"))),
            (Area::EndSide, Node::tab(id("helios.stacks"))),
        ],
        hidden: helios_panels()
            .iter()
            .map(|s| s.id.clone())
            .filter(|p| {
                !shown.contains(&p.as_str())
                    && !["helios.library.explore", "helios.library.details"].contains(&p.as_str())
            })
            .collect(),
        ..egui_pop::model::layout::Layout::default()
    };
    h.state_mut().set_layout(old);
    settle(&mut h, &mut persist, 4.0);
    // Declared since and open by default, Explore and the Photo details
    // join it in their areas; the Filters only filter.
    assert_eq!(area(&h, "helios.library.explore"), Some(Area::StartSide));
    assert_eq!(area(&h, "helios.library.details"), Some(Area::EndSide));
    let filters = h.state().target_rect("helios.filters").unwrap();
    let in_filters = |h: &Harness<'_, Shell>, label: &str| {
        h.query_all_by_label(label)
            .any(|n| filters.contains(n.rect().center()))
    };
    assert!(!in_filters(&h, "Physical"), "no sources in the Filters");
    assert!(
        !in_filters(&h, "No image under the cursor"),
        "no marks in the Filters"
    );
    // The sources are Explore's, drawn once.
    run(&mut h, "helios.library.explore.focus", Value::Null);
    settle(&mut h, &mut persist, 5.0);
    let explore = h.state().target_rect("helios.library.explore").unwrap();
    let modes: Vec<egui::Rect> = h.query_all_by_label("Physical").map(|n| n.rect()).collect();
    assert_eq!(modes.len(), 1, "{modes:?}");
    assert!(
        explore.contains(modes[0].center()),
        "{modes:?} in {explore:?}"
    );
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// Closes the panel `panel` in the window's layout, as its tab's close
/// button does.
fn close_panel(h: &mut Harness<'static, Shell>, panel: &str) {
    let panel = egui_pop::model::ids::PanelId::new(panel).unwrap();
    let mut layout = h.state().layout().clone();
    assert!(layout.remove(&panel), "{panel} was open");
    layout.hidden.push(panel);
    h.state_mut().set_layout(layout);
}

/// What the journal said on a library point (`helios.library.scope`,
/// `helios.library.filters`), in order.
fn said_on(h: &Harness<'_, Shell>, point: &str) -> Vec<Value> {
    h.state()
        .app()
        .handle()
        .events_since(0)
        .into_iter()
        .filter(|e| e.name == point)
        .map(|e| e.data.clone())
        .collect()
}

/// The commander's two ways into the photos, linked over the bus:
/// Explore stacked above the Filters on the start side, left of the
/// grid; the scope Explore sets (a folder) and the filters typed in the
/// Filters' search narrow the grid together, the filters within the
/// scope; Explore's dates count their photos after the filters, not the
/// scope ("2 of 3"), and again once the filters go.
#[test]
fn explore_and_the_filters_stack_left_and_the_filters_narrow_within_the_scope() {
    use egui_pop::model::panels::Area;
    let root = temp("commander-linked");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    settle(&mut h, &mut persist, 1.0);
    assert_eq!(area(&h, "helios.library.explore"), Some(Area::StartSide));
    assert_eq!(area(&h, "helios.filters"), Some(Area::StartSide));
    // Stacked: Explore's switch above the Filters' search, both left of
    // the grid.
    let switch = h.get_by_label("Dates").rect();
    let search = h.get_by_label("Search images").rect();
    let grid_x = h.get_by_label("a.jpg").rect().min.x;
    assert!(switch.max.y <= search.min.y, "{switch:?} above {search:?}");
    assert!(switch.max.x < grid_x && search.max.x < grid_x);

    h.get_by_label("Dates").click();
    settle(&mut h, &mut persist, 2.0);
    let year = {
        let library = h.state().library();
        library.entry(&id(1).hex()).unwrap().day.clone().unwrap()[..4].to_string()
    };
    h.get_by_label(&format!("{year}, 3"));

    // The scope: the `raw` folder (c.nef).
    let raw = root.join("raw").to_string_lossy().into_owned();
    run(&mut h, "library.folder", json!({ "path": raw }));
    settle(&mut h, &mut persist, 3.0);
    assert_eq!(grid(&h), ["c.nef"]);

    // A filter clicked in the Filters' facets: red, within the scope
    // (a.jpg is red too, out of it).
    h.get_by_label("red 1").click();
    settle(&mut h, &mut persist, 4.0);
    assert_eq!(h.state().library().filters(), "label:red");
    assert_eq!(grid(&h), ["c.nef"], "the filter within the scope");
    // Explore counts after the filters, whatever the scope: two red.
    settle(&mut h, &mut persist, 5.0);
    h.get_by_label(&format!("{year}, 2 of 3"));

    // A filter no photo of the scope passes: the grid empties, the scope
    // stays, the dates count the one photo passing (a.jpg).
    run(
        &mut h,
        "library.filter.set",
        json!({ "query": "rating>=1 label:red" }),
    );
    settle(&mut h, &mut persist, 6.0);
    settle(&mut h, &mut persist, 6.5);
    assert_eq!(h.state().library().filters(), "rating>=1 label:red");
    assert!(grid(&h).is_empty(), "{:?}", grid(&h));
    h.get_by_label(&format!("{year}, 1 of 3"));
    assert!(h.state().library().folder().is_some(), "the scope kept");

    // Dropped, as an agent drops them: the scope's photos, the counts
    // as they are.
    run(&mut h, "library.filter.clear", json!({}));
    settle(&mut h, &mut persist, 7.0);
    assert_eq!(grid(&h), ["c.nef"]);
    h.get_by_label(&format!("{year}, 3"));
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// `library.filter.set` from an agent changes the grid as a click does:
/// the same filter in force, the scope kept, both points passed and said
/// on the journal with Explore's listener; a scoping term or a fault is
/// refused at once.
#[test]
fn an_agent_s_filter_set_narrows_the_grid_as_a_click_and_is_said_on_the_bus() {
    let root = temp("commander-agent");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    settle(&mut h, &mut persist, 1.0);
    let agent = Origin::Agent("helper".into());
    h.state_mut()
        .run("library.browse", json!({ "date": "1970" }), agent.clone())
        .unwrap();
    settle(&mut h, &mut persist, 2.0);
    h.state_mut()
        .run(
            "library.filter.set",
            json!({ "query": "label:red" }),
            agent.clone(),
        )
        .unwrap();
    settle(&mut h, &mut persist, 3.0);
    assert_eq!(grid(&h), ["a.jpg", "c.nef"]);
    let library = h.state().library();
    assert_eq!(library.scope(), "captured:1970");
    assert_eq!(library.filters(), "label:red");
    drop(library);

    // The same filter clicked by the user in the facets: the same grid.
    run(&mut h, "library.filter.clear", json!({}));
    settle(&mut h, &mut persist, 4.0);
    assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"]);
    assert_eq!(h.state().library().scope(), "captured:1970", "kept");
    h.get_by_label("red 2").click();
    settle(&mut h, &mut persist, 5.0);
    assert_eq!(grid(&h), ["a.jpg", "c.nef"]);
    assert_eq!(h.state().library().scope(), "captured:1970");
    assert_eq!(h.state().library().filters(), "label:red", "as the agent's");

    // Said on the bus: the scope once, the filters at each change, each
    // with Explore's counts listener.
    let scope = said_on(&h, "helios.library.scope");
    assert_eq!(scope[0]["scope"], json!("captured:1970"));
    assert_eq!(scope[0]["ran"], json!(["helios.library.explore.counts"]));
    let filters: Vec<Value> = said_on(&h, "helios.library.filters")
        .iter()
        .map(|d| d["filters"].clone())
        .collect();
    assert_eq!(filters, [json!("label:red"), json!(""), json!("label:red")]);
    let bus = h.state().app().handle().bus();
    for point in ["helios.library.scope", "helios.library.filters"] {
        let listeners: Vec<String> = bus
            .listeners(point)
            .unwrap_or_default()
            .into_iter()
            .map(|l| l.id)
            .collect();
        assert_eq!(listeners, ["helios.library.explore.counts"], "{point}");
    }

    // Refused at once: a scope (library.browse's), a fault.
    for query in [json!("vfolder:Japan"), json!("(rating>=1"), json!(3)] {
        assert!(
            h.state_mut()
                .run(
                    "library.filter.set",
                    json!({ "query": query }),
                    agent.clone()
                )
                .is_err(),
            "{query}"
        );
    }
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// Each panel works alone. Explore closed: the Filters filter the whole
/// library, and draw no sources (they only filter).
/// The Filters closed: Explore scopes without filters; filters set
/// before still narrow the grid, said by a chip at Explore's top whose
/// removal drops them.
#[test]
fn explore_and_the_filters_each_work_alone() {
    let root = temp("commander-alone");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    settle(&mut h, &mut persist, 1.0);

    // Explore closed: the Filters alone, over every photo.
    close_panel(&mut h, "helios.library.explore");
    settle(&mut h, &mut persist, 2.0);
    assert_eq!(area(&h, "helios.library.explore"), None);
    filter(&mut h, &mut persist, "label:red");
    settle(&mut h, &mut persist, 3.0);
    assert_eq!(grid(&h), ["a.jpg", "c.nef"], "the whole library filtered");
    assert_eq!(h.state().library().scope(), "");
    let filters = h.state().target_rect("helios.filters").unwrap();
    assert!(
        !h.query_all_by_label("Dates")
            .any(|n| filters.contains(n.rect().center())),
        "the Filters only filter: the sources are Explore's, open or closed"
    );

    // Explore back, the Filters closed: the filters still in force are
    // said by a chip in Explore; a scope set there keeps them.
    run(&mut h, "helios.library.explore.focus", Value::Null);
    settle(&mut h, &mut persist, 4.0);
    close_panel(&mut h, "helios.filters");
    settle(&mut h, &mut persist, 5.0);
    assert_eq!(area(&h, "helios.filters"), None);
    let explore = h.state().target_rect("helios.library.explore").unwrap();
    let chip = h.get_by_label("Remove Filtered: label:red").rect();
    assert!(explore.contains(chip.center()), "{chip:?} in {explore:?}");
    let raw = root.join("raw").to_string_lossy().into_owned();
    run(&mut h, "library.folder", json!({ "path": raw }));
    settle(&mut h, &mut persist, 6.0);
    assert_eq!(grid(&h), ["c.nef"]);
    // The chip removed: Explore scopes alone.
    h.get_by_label("Remove Filtered: label:red").click();
    settle(&mut h, &mut persist, 7.0);
    assert_eq!(h.state().library().filters(), "");
    assert!(h.query_by_label("Remove Filtered: label:red").is_none());
    run(&mut h, "library.folder", json!({ "path": Value::Null }));
    settle(&mut h, &mut persist, 8.0);
    assert_eq!(grid(&h), ["a.jpg", "b.jpg", "c.nef"]);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// How many photos the album named `name` holds.
fn album_count(h: &Harness<'_, Shell>, name: &str) -> usize {
    albums(h)
        .into_iter()
        .find(|(n, _)| n == name)
        .map_or_else(|| panic!("no album {name}"), |(_, count)| count)
}

/// Undoes the library's last step.
fn undo(history: &helios_gui::library_history::LibraryHistory) {
    let undone = history.undo(
        &egui_pop::api::history::Request::new(helios_gui::library_history::LIBRARY),
        &egui_pop::model::commands::Origin::User,
    );
    assert!(
        matches!(undone, egui_pop::api::history::Answer::Done(Ok(_))),
        "{undone:?}"
    );
}

/// The file commander's F5 and F6 between the Compare panes template's
/// two grids (`docs/design/library.md`, section 8): F5 adds the
/// selection to the other pane's album, F6 moves it there out of this
/// pane's, each one step that Ctrl+Z takes back. Files never move.
#[test]
fn f5_copies_and_f6_moves_the_selection_to_the_other_pane_s_album_each_undone() {
    use helios_gui::library::MAIN_GALLERY;
    use helios_gui::library_views::SECOND_PANE;
    let root = temp("commander-keys");
    let path = vault_file(&root);
    let (config, ws) = workspace(&root);
    let (mut h, mut persist) = open(&config, &ws, &path);
    let history = h.state().library_history();
    {
        let vault = persist.vault().clone();
        history.set_apply(Arc::new(move |changes, forward| {
            if forward {
                vault.replay(changes)
            } else {
                vault.revert(changes)
            }
        }));
    }
    run(
        &mut h,
        "library.collection.create",
        json!({ "name": "Trip", "images": [id(1).hex(), id(2).hex()] }),
    );
    run(
        &mut h,
        "library.collection.create",
        json!({ "name": "Best", "images": [] }),
    );
    settle(&mut h, &mut persist, 1.0);
    assert_eq!(album_count(&h, "Trip"), 2);
    assert_eq!(album_count(&h, "Best"), 0);

    // Compare panes: Trip on the left, Best on the right.
    let app = h.state().app().handle().clone();
    assert!(egui_pop::api::arrangements::switch(&app, helios_gui::PANES).ok());
    settle(&mut h, &mut persist, 2.0);
    for (gallery, album) in [(MAIN_GALLERY, "trip"), (SECOND_PANE, "best")] {
        h.state_mut()
            .library_mut()
            .with_gallery(gallery, |l| l.set_collection(Some(album)));
    }
    settle(&mut h, &mut persist, 3.0);

    // a selected in the left pane, its grid focused: F5 copies it right.
    h.state_mut()
        .library_mut()
        .with_gallery(MAIN_GALLERY, |l| l.select_ids(&[id(1).hex()]));
    app.focus_panel(&egui_pop::model::ids::PanelId::new("helios.vault").unwrap());
    settle(&mut h, &mut persist, 4.0);
    h.key_press(Key::F5);
    settle(&mut h, &mut persist, 5.0);
    assert_eq!(album_count(&h, "Best"), 1, "F5 added a to Best");
    assert_eq!(album_count(&h, "Trip"), 2, "and left it in Trip");
    // Ctrl+Z: the copy taken back.
    undo(&history);
    settle(&mut h, &mut persist, 8.0);
    assert_eq!(album_count(&h, "Best"), 0);

    // F6: a leaves Trip for Best, one step.
    h.key_press(Key::F6);
    settle(&mut h, &mut persist, 11.0);
    assert_eq!(album_count(&h, "Best"), 1, "F6 put a in Best");
    assert_eq!(album_count(&h, "Trip"), 1, "and took it out of Trip");
    assert_eq!(
        history.line().undo.last().unwrap().label.text,
        "Move 1 photos to the other pane"
    );
    undo(&history);
    settle(&mut h, &mut persist, 14.0);
    assert_eq!(album_count(&h, "Best"), 0);
    assert_eq!(album_count(&h, "Trip"), 2);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// Presses at `from` and moves to `to` over a few frames, the button
/// held: a drag mid-way, as a hand holds it over a target.
fn hold_drag(h: &mut Harness<'static, Shell>, from: egui::Pos2, to: egui::Pos2) {
    h.drag_at(from);
    h.settle();
    for i in 1..=6 {
        h.hover_at(from + (to - from) * (i as f32 / 6.0));
        h.settle();
    }
    h.settle();
}

/// Lets a held drag go without a drop: `Escape` cancels it.
fn cancel_drag(h: &mut Harness<'static, Shell>, at: egui::Pos2) {
    h.key_press(Key::Escape);
    h.drop_at(at);
    h.settle();
}

/// Each drag source of the Library carries the ghost the registry
/// declares for its payload (`panel_registry::DragDecl`), and each target
/// it hovers gives its verdict, shown as a symbol on the ghost: photos (a
/// thumbnail stack and their count) over an album (add) and over a smart
/// album (refused), over a keyword (tag) and over a virtual folder
/// (link); a keyword (its tag icon and name) over a photo (tag); a
/// virtual folder (its folder icon and name) over another (move) and over
/// itself (refused). Mid-drag pictures regenerated by the box's
/// `gui-snapshots` job with `test=library_filter`.
#[test]
fn drag_sources_carry_their_declared_ghost_and_targets_give_their_verdict() {
    use crate::shot::Shots as _;
    use egui_pop::api::bus::drag::{self, Action, Ghost, Verdict};
    use helios_library::vfolders;

    let root = temp("drag-ghosts");
    let path = vault_file(&root);
    {
        let mut store = SqliteStore::open(&path).unwrap();
        store
            .set_field(&id(1), "tags", Some(&json!(["sea"])))
            .unwrap();
    }
    let (mut h, mut persist) = window(&root, &path);
    run(
        &mut h,
        "library.collection.create",
        json!({ "name": "Trip", "images": [id(3).hex()] }),
    );
    run(
        &mut h,
        "library.collection.create",
        json!({ "name": "Best", "kind": "smart", "rules": {"match": "all", "rules": [
            {"field": "rating", "op": ">=", "value": 3},
        ]} }),
    );
    {
        let vrun = |command: &str, args: Value| {
            vfolders::run(persist.vault(), command, &args).unwrap();
        };
        vrun(vfolders::CREATE, json!({ "name": "Japan" }));
        vrun(vfolders::CREATE, json!({ "name": "Kyoto" }));
    }
    h.state_mut().library_mut().forget_vfolders();
    h.state_mut()
        .library_mut()
        .select_ids(&[id(1).hex(), id(2).hex()]);
    settle(&mut h, &mut persist, 1.0);
    let row = |h: &Harness<'_, Shell>, label: &str| h.get_by_label(label).rect().center();
    let tab = |h: &mut Harness<'static, Shell>, persist: &mut Persist<SqliteStore>, name: &str| {
        h.query_all_by_label(name).next().unwrap().click();
        settle(h, persist, 2.0);
    };
    let around = |at: egui::Pos2| {
        egui::Rect::from_min_max(at - egui::vec2(120.0, 40.0), at + egui::vec2(220.0, 150.0))
    };
    let mut results = egui_kittest::SnapshotResults::new();
    let shown = |h: &Harness<'_, Shell>| drag::shown(&h.ctx).expect("a ghost shown");
    let photos = |shown: &drag::GhostShown| {
        assert!(
            matches!(shown.ghost, Ghost::Thumbs { count: 2, .. }),
            "{:?}",
            shown.ghost
        );
    };

    // Photos over an album, then over a smart album.
    tab(&mut h, &mut persist, "Albums");
    let (from, to) = (cell_at(&h, "a.jpg"), row(&h, "Trip, 1"));
    hold_drag(&mut h, from, to);
    let s = shown(&h);
    photos(&s);
    assert_eq!(s.verdict, Some(Verdict::Takes(Some(Action::Add))));
    results.add(h.try_shot_of("drag-ghost-photos-album-pop-dark-1x", around(to)));
    cancel_drag(&mut h, to);
    let to = h
        .query_all_by(|n| n.label().is_some_and(|l| l.contains("Best")))
        .next()
        .unwrap()
        .rect()
        .center();
    hold_drag(&mut h, from, to);
    let s = shown(&h);
    photos(&s);
    assert_eq!(s.verdict, Some(Verdict::Refuses));
    results.add(h.try_shot_of("drag-ghost-photos-refused-pop-dark-1x", around(to)));
    cancel_drag(&mut h, to);

    // A keyword over a photo; photos over a keyword.
    tab(&mut h, &mut persist, "Keywords");
    let (from, to) = (row(&h, "sea, 1"), cell_at(&h, "c.nef"));
    hold_drag(&mut h, from, to);
    let s = shown(&h);
    assert_eq!(s.ghost, Ghost::object("phosphor:tag", "sea"));
    assert_eq!(s.verdict, Some(Verdict::Takes(Some(Action::Tag))));
    results.add(h.try_shot_of("drag-ghost-keyword-pop-dark-1x", around(to)));
    cancel_drag(&mut h, to);
    let (from, to) = (cell_at(&h, "a.jpg"), row(&h, "sea, 1"));
    hold_drag(&mut h, from, to);
    let s = shown(&h);
    photos(&s);
    assert_eq!(s.verdict, Some(Verdict::Takes(Some(Action::Tag))));
    cancel_drag(&mut h, to);

    // A virtual folder over another, over itself; photos over one.
    tab(&mut h, &mut persist, "Folders");
    let (from, to) = (row(&h, "Japan, 0"), row(&h, "Kyoto, 0"));
    hold_drag(&mut h, from, to);
    let s = shown(&h);
    assert_eq!(s.ghost, Ghost::object("folder", "Japan"));
    assert_eq!(s.verdict, Some(Verdict::Takes(Some(Action::Move))));
    results.add(h.try_shot_of("drag-ghost-folder-pop-dark-1x", around(to)));
    cancel_drag(&mut h, to);
    let from = row(&h, "Japan, 0");
    hold_drag(&mut h, from, from + egui::vec2(4.0, 2.0));
    assert_eq!(shown(&h).verdict, Some(Verdict::Refuses));
    cancel_drag(&mut h, from);
    let (from, to) = (cell_at(&h, "a.jpg"), row(&h, "Japan, 0"));
    hold_drag(&mut h, from, to);
    let s = shown(&h);
    photos(&s);
    assert_eq!(s.verdict, Some(Verdict::Takes(Some(Action::Link))));
    cancel_drag(&mut h, to);
    drop(results);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// Explore's Keywords on the shared tree: a `|` path whose levels each
/// hold one branch and no photo of their own is one row, its levels
/// joined by ` / ` as in Visual Studio Code's explorer, counted, and a
/// click on it scopes the grid to its last branch.
#[test]
fn the_keyword_tree_compacts_a_lone_branch_into_one_counted_row() {
    let root = temp("keywords-compact");
    let path = vault_file(&root);
    {
        let mut store = SqliteStore::open(&path).unwrap();
        store
            .set_field(&id(1), "tags", Some(&json!(["Places|France|Paris"])))
            .unwrap();
        store
            .set_field(&id(2), "tags", Some(&json!(["Places|France|Paris", "sea"])))
            .unwrap();
    }
    let (mut h, mut persist) = window(&root, &path);
    h.get_by_label("Keywords").click();
    settle(&mut h, &mut persist, 1.0);
    h.get_by_label("sea, 1");
    assert!(h.query_by_label("Places, 2").is_none(), "no row of its own");
    h.get_by_label("Places / France / Paris, 2").click();
    settle(&mut h, &mut persist, 2.0);
    assert_eq!(
        h.state().library().keyword().as_deref(),
        Some("Places|France|Paris")
    );
    assert_eq!(grid(&h), ["a.jpg", "b.jpg"]);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// Explore's Albums on the shared tree: a set holding one album is one
/// row with it (`Travel / Japan`), the album's count, a click on it
/// scoping the grid to the album.
#[test]
fn the_album_tree_compacts_a_set_holding_one_album() {
    let root = temp("albums-compact");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    h.get_by_label("Albums").click();
    settle(&mut h, &mut persist, 1.0);
    run(
        &mut h,
        "library.collection.create",
        json!({ "name": "Japan", "images": [id(1).hex(), id(2).hex()] }),
    );
    run(
        &mut h,
        "library.collection.create",
        json!({ "kind": "set", "name": "Travel" }),
    );
    settle(&mut h, &mut persist, 2.0);
    run(
        &mut h,
        "library.collection.move",
        json!({ "id": "japan", "set": "travel" }),
    );
    settle(&mut h, &mut persist, 3.0);
    assert!(h.query_by_label("Travel, 2").is_none(), "no row of its own");
    h.get_by_label("Travel / Japan, 2").click();
    settle(&mut h, &mut persist, 4.0);
    assert_eq!(h.state().library().collection().as_deref(), Some("japan"));
    assert_eq!(grid(&h), ["a.jpg", "b.jpg"]);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// Explore's Dates on the shared tree, not compacted: a year holding a
/// single month keeps the year, the month and the day as rows of their
/// own, each counted.
#[test]
fn the_dates_tree_keeps_year_month_and_day_rows() {
    let root = temp("dates-levels");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    h.get_by_label("Dates").click();
    settle(&mut h, &mut persist, 1.0);
    let days: Vec<String> = {
        let library = h.state().library();
        library
            .shown()
            .iter()
            .filter_map(|id| library.entry(id).unwrap().day.clone())
            .collect()
    };
    let in_ = |prefix: &str| days.iter().filter(|d| d.starts_with(prefix)).count();
    let (year, month, day) = (&days[0][..4], &days[0][..7], &days[0][..10]);
    h.get_by_label(&format!("{year}, {}", in_(year)));
    h.get_by_label(&format!("Show or hide {year}")).click();
    settle(&mut h, &mut persist, 2.0);
    h.get_by_label(&format!("{month}, {}", in_(month)));
    h.get_by_label(&format!("Show or hide {month}")).click();
    settle(&mut h, &mut persist, 3.0);
    h.get_by_label(&format!("{day}, {}", in_(day))).click();
    settle(&mut h, &mut persist, 4.0);
    assert_eq!(h.state().library().date().as_deref(), Some(day));
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}

/// Explore's Imports on the shared tree: the sessions grouped by source,
/// then by day, newest first, each group counted; a source of one day of
/// one session is one row, and a click on it scopes the grid to the
/// session.
#[test]
fn the_import_tree_groups_by_source_then_day_and_compacts_a_lone_session() {
    use helios_gui::library::ImportSession;
    let root = temp("imports-tree");
    let path = vault_file(&root);
    let (mut h, mut persist) = window(&root, &path);
    h.get_by_label("Imports").click();
    settle(&mut h, &mut persist, 1.0);
    // Noon UTC: one day in the box's time zone.
    let noon = 1_764_590_400;
    let session = |id: &str, source: &str, when: u64, count: u64| ImportSession {
        id: id.into(),
        when,
        source: source.into(),
        count,
    };
    let sessions = vec![
        session("s1", "card", noon, 3),
        session("s2", "card", noon + 600, 2),
        session("s4", "Google Photos", noon + 86_400, 7),
    ];
    let (day, google) = (sessions[0].day(), sessions[2].clone());
    h.state_mut().library_mut().set_imports(sessions);
    settle(&mut h, &mut persist, 2.0);
    // The card: one day of two sessions, compacted with that day.
    h.get_by_label(&format!("card / {day}, 5"));
    let lone = format!("Google Photos / {} / {}, 7", google.day(), google.time());
    h.get_by_label(&lone).click();
    settle(&mut h, &mut persist, 3.0);
    assert_eq!(h.state().library().import_session().as_deref(), Some("s4"));
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&root);
}
