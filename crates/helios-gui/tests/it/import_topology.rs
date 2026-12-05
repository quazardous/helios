//! The import window is the home of the Import topology, laid out from
//! its template (data): the connectors' sources as its navigator on the
//! start side, the photos to import as its display and core in the
//! centre, the connector detail as its inspector on the end side. Each
//! is a panel of the window's own areas, and they know one another only
//! through the import's state.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use egui_pop::model::ids::PanelId;
use egui_pop::model::panels::Area;
use helios_gui::{Shell, headless, helios_panels};
use helios_shell::commands::Origin;
use serde_json::{Value, json};

const SOURCES: &str = "helios.import.sources";
const PHOTOS: &str = "helios.import.photos";
const DETAIL: &str = "helios.import.detail";

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "helios-gui-import-topology-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// `n` small JPEGs in `folder`, named after it.
fn photos(folder: &Path, n: usize) -> Vec<PathBuf> {
    std::fs::create_dir_all(folder).unwrap();
    let stem = folder.file_name().unwrap().to_string_lossy().into_owned();
    (0..n)
        .map(|i| {
            let img = image::RgbImage::from_fn(32, 24, |x, y| {
                image::Rgb([(x as usize + i) as u8, (y * 3) as u8, (i * 4) as u8])
            });
            let path = folder.join(format!("{stem}_{i:02}.JPG"));
            img.save(&path).unwrap();
            path
        })
        .collect()
}

/// The import window open on `sources`, the first one selected.
fn window(sources: &[&Path]) -> Harness<'static, Shell> {
    let mut h = headless::harness(Shell::new(helios_panels(), None), vec2(1280.0, 800.0));
    h.run();
    h.state_mut()
        .run(
            "library.importWindow",
            json!({ "paths": sources }),
            Origin::User,
        )
        .unwrap();
    h.run_steps(5);
    h
}

/// Steps frames until every source selected is read through (20 s at
/// most), then a few more for the grid to follow.
fn read_through(h: &mut Harness<'static, Shell>) {
    let deadline = Instant::now() + Duration::from_secs(20);
    h.step();
    while !h.state().import_read() {
        assert!(Instant::now() < deadline, "the sources not read in 20 s");
        std::thread::sleep(Duration::from_millis(20));
        h.step();
    }
    h.run_steps(5);
}

/// The Import topology the bus was told of.
fn import_topology(h: &Harness<'static, Shell>) -> Value {
    let all = h.state().studio_topologies();
    all["topologies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["template"] == "import")
        .unwrap_or_else(|| panic!("no Import topology: {all}"))
        .clone()
}

/// Where the panel `id` is placed: its window and area.
fn place(h: &Harness<'static, Shell>, id: &str) -> Option<(String, Area)> {
    let layout = h.state().app().handle().layout();
    layout
        .window_place(&PanelId::new(id).unwrap())
        .map(|(w, a)| (w.to_string(), a))
}

/// The photos the grid lists, by path, sorted.
fn listed(h: &Harness<'static, Shell>) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = h
        .state()
        .import_browser()
        .map(|b| b.entries().iter().map(|e| e.path.clone()).collect())
        .unwrap_or_default();
    paths.sort();
    paths
}

#[test]
fn the_import_window_opens_as_its_topology_with_its_three_panels() {
    let dir = temp("open");
    let trip = dir.join("Trip");
    photos(&trip, 2);
    let mut h = window(&[&trip]);
    assert!(h.state().import_window_open());
    // Each panel of the template in the window's own areas: the owner's
    // three zones.
    assert_eq!(place(&h, SOURCES), Some(("import".into(), Area::StartSide)));
    assert_eq!(place(&h, PHOTOS), Some(("import".into(), Area::Center)));
    assert_eq!(place(&h, DETAIL), Some(("import".into(), Area::EndSide)));
    // One topology on the bus, the photos its core, the window its home.
    let t = import_topology(&h);
    assert_eq!(t["core"], PHOTOS, "{t}");
    assert_eq!(t["home"], "import", "{t}");
    let roles: Vec<(String, String)> = t["panels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            assert_eq!(p["window"], "import", "{t}");
            (
                p["panel"].as_str().unwrap().to_string(),
                p["role"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        roles,
        [
            (PHOTOS.to_string(), "display".to_string()),
            (SOURCES.to_string(), "navigator".to_string()),
            (DETAIL.to_string(), "inspector".to_string()),
        ]
    );
    // Each panel draws its part: a tab of each, the footer under the
    // photos.
    for title in ["Import sources", "Photos to import", "Import detail"] {
        let _ = h.get_by_label(title);
    }
    let _ = h.get_by_label("Cancel");
    // Closed, the window takes its topology with it.
    h.get_by_label("Cancel").click();
    h.run_steps(5);
    assert!(!h.state().import_window_open());
    let all = h.state().studio_topologies();
    assert!(
        all["topologies"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["template"] != "import"),
        "{all}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn selecting_a_source_fills_the_inspector_with_its_detail() {
    let dir = temp("select");
    let (trip, garden) = (dir.join("Trip"), dir.join("Garden"));
    photos(&trip, 2);
    photos(&garden, 3);
    let mut h = window(&[&trip, &garden]);
    let _ = h.get_by_label("Trip: the default choices");
    assert!(h.query_by_label("Garden: the default choices").is_none());
    h.get_by_label("Garden").click();
    h.run_steps(5);
    let _ = h.get_by_label("Garden: the default choices");
    assert!(h.query_by_label("Trip: the default choices").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_photos_display_shows_the_selected_source_s_photos() {
    let dir = temp("photos");
    let (trip, garden) = (dir.join("Trip"), dir.join("Garden"));
    let trip_photos = photos(&trip, 2);
    let garden_photos = photos(&garden, 3);
    let mut h = window(&[&trip, &garden]);
    read_through(&mut h);
    assert_eq!(listed(&h), trip_photos);
    let _ = h.get_by_label("Import 2");
    h.get_by_label("Garden").click();
    h.run_steps(3);
    read_through(&mut h);
    assert_eq!(listed(&h), garden_photos);
    let _ = h.get_by_label("Import 3");
    let _ = std::fs::remove_dir_all(&dir);
}
