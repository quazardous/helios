//! The Compare focus, driven as a user drives it, through the
//! accessibility tree: three photos selected in the Library, its Compare
//! button opens them side by side in the Compare place, zoom follows
//! across the photos until the sync is turned off, the arrow keys move
//! the active photo, and the active photo is rated from its marks and
//! from the keys, the gallery's selection and cursor left alone. File > New workspace lists "Compare", and a workspace
//! made from it opens in Compare.
//!
//! The snapshots (`tests/snapshots/compare-*.png`, thresholds in the
//! workspace's `kittest.toml`) are regenerated on the bench box:
//! `UPDATE_SNAPSHOTS=1 cargo test -p helios-gui --test it compare_focus::`
//! (the box's `gui-snapshots` job with `test=compare_focus`).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::accesskit::Role;
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use egui_pop::viewport::Zoom;
use helios_gui::library::Entry;
use helios_gui::{Shell, headless, helios_panels};
use helios_shell::commands::Origin;
use helios_thumbs::{Key as ThumbKey, ThumbCache};
use serde_json::{Value, json};

use crate::shot::Shots as _;

const PHOTOS: [&str; 3] = ["a", "b", "c"];

fn names() -> Vec<String> {
    PHOTOS.iter().map(ToString::to_string).collect()
}

fn entries() -> Vec<Entry> {
    PHOTOS
        .iter()
        .enumerate()
        .map(|(n, id)| Entry {
            id: (*id).into(),
            name: format!("IMG_000{}.jpg", n + 1),
            ..Entry::default()
        })
        .collect()
}

/// A folder of its own for each window (the same name each run: the
/// window's title shows it).
fn temp(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("helios-gui-compare-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("photos")).unwrap();
    dir
}

/// A workspace's window with three photos, all selected, drawn headless.
fn library(name: &str, scale: f32) -> Harness<'static, Shell> {
    let dir = temp(name);
    let mut shell = Shell::builder(helios_panels(), Some(dir.join("ui")))
        .workspace(&dir.join("photos"))
        .build();
    shell.load_layout().unwrap();
    shell.set_library(entries());
    shell.library_mut().select_ids(&names());
    let mut h = headless::harness_at(shell, vec2(1280.0, 800.0), scale);
    h.run();
    h
}

fn run(h: &mut Harness<'_, Shell>, command: &str, args: Value) -> Value {
    h.state_mut()
        .run(command, args, Origin::User)
        .unwrap_or_else(|e| panic!("{command}: {e}"))
}

/// The place shown, as the `when` clauses read it.
fn place(h: &Harness<'_, Shell>) -> String {
    h.state().app().handle().context().get("place").to_string()
}

fn rating(h: &Harness<'_, Shell>, id: &str) -> u8 {
    h.state().library().entry(id).unwrap().rating as u8
}

/// Zooms by `factor` with the pointer over the photo named `name` (its
/// pane, a list item of the Compare surface).
fn zoom_over(h: &mut Harness<'_, Shell>, name: &str, factor: f32) {
    h.get_by_role_and_label(Role::ListItem, name).hover();
    h.run();
    h.event(egui::Event::Zoom(factor));
    h.run();
}

#[test]
fn compare_three_photos_sync_their_zoom_and_rate_the_active_one() {
    let mut h = library("scenario", 1.0);
    run(&mut h, "helios.vault.focus", json!(null));
    h.run();
    // The Library's Compare button, as a user clicks it.
    h.get_by_role_and_label(Role::Button, "Compare").click();
    h.run();
    h.run();
    let photos = h.state().comparison().photos().to_vec();
    assert_eq!(photos, names(), "the three selected photos compared");
    assert_eq!(place(&h), "helios.comparison");
    // The first photo is active, the culling keys' target; the
    // gallery's selection stays as it was.
    let active = |h: &Harness<'_, Shell>| {
        let c = h.state().comparison();
        c.active(c.photos()).cloned()
    };
    assert_eq!(active(&h).as_deref(), Some("a"));
    assert_eq!(h.state().library().selection(), names());
    // Synchronised by default: zooming one zooms every photo.
    assert!(h.state().comparison().synced);
    zoom_over(&mut h, "IMG_0001.jpg", 2.0);
    let zooms = |h: &Harness<'_, Shell>| {
        let c = h.state().comparison();
        [0, 1, 2].map(|i| c.view(i).zoom)
    };
    // One view for the three: zoomed in from fit, the same zoom each.
    let synced = zooms(&h);
    assert!(
        synced[0] != Zoom::Fit && synced.iter().all(|z| *z == synced[0]),
        "{synced:?}"
    );
    // Off, through its checkbox: the next zoom stays on its photo.
    h.get_by_role_and_label(Role::CheckBox, "Sync zoom and pan")
        .click();
    h.run();
    assert!(!h.state().comparison().synced);
    // Unlinked, each photo keeps the zoom it showed.
    assert_eq!(zooms(&h), synced, "unsynced panes keep their zoom");
    zoom_over(&mut h, "IMG_0003.jpg", 3.0);
    let z = zooms(&h);
    assert_eq!(z[0], synced[0], "the others keep theirs: {z:?}");
    assert_ne!(z[2], synced[2], "the hovered photo zoomed: {z:?}");
    assert_ne!(z[0], z[2], "the others do not follow it: {z:?}");
    // On again: every photo shares the view.
    h.get_by_role_and_label(Role::CheckBox, "Sync zoom and pan")
        .click();
    h.run();
    assert!(h.state().comparison().synced);
    // The arrow keys move the active photo, the selection left alone.
    run(&mut h, "helios.compare.focus", json!(null));
    h.run();
    h.key_press(Key::ArrowRight);
    h.run();
    h.run();
    assert_eq!(active(&h).as_deref(), Some("b"));
    h.key_press(Key::ArrowLeft);
    h.key_press(Key::ArrowLeft);
    h.run();
    h.run();
    assert_eq!(active(&h).as_deref(), Some("c"), "wraps around");
    h.key_press(Key::ArrowLeft);
    h.run();
    h.run();
    assert_eq!(active(&h).as_deref(), Some("b"));
    assert_eq!(h.state().library().selection(), names());
    // Rated from its marks: the stars of the active photo.
    h.get_by_role_and_label(Role::Slider, "Active photo's rating")
        .click();
    h.run();
    let stars = rating(&h, "b");
    assert!((1..=5).contains(&stars), "rated from its stars: {stars}");
    assert_eq!((rating(&h, "a"), rating(&h, "c")), (0, 0));
    // And from the keys, as in the Library.
    run(&mut h, "helios.compare.focus", json!(null));
    h.run();
    h.key_press(Key::Num4);
    h.run();
    assert_eq!(rating(&h, "b"), 4);
    assert_eq!((rating(&h, "a"), rating(&h, "c")), (0, 0));
}

#[test]
fn compare_needs_two_known_photos_and_leaves_with_its_place() {
    let mut h = library("needs-two", 1.0);
    h.state().library_mut().select_ids(&["a".to_string()]);
    // Refused (its error goes to the notes): one photo, an unknown one.
    for args in [json!(null), json!({ "images": ["a", "zz"] })] {
        run(&mut h, "library.compare", args);
        h.run();
        assert!(h.state().comparison().photos().is_empty());
        assert_ne!(place(&h), "helios.comparison");
    }
    // By ids, as an agent asks; the first is active.
    run(&mut h, "library.compare", json!({ "images": ["c", "a"] }));
    h.run();
    assert_eq!(h.state().comparison().photos(), ["c", "a"]);
    assert_eq!(h.state().library().selection(), ["a"], "left alone");
    // Leaving the place leaves the photos: the Compare tab compares the
    // selection again.
    run(&mut h, "view.library", json!(null));
    h.run();
    assert!(h.state().comparison().photos().is_empty());
}

#[test]
fn new_workspace_offers_compare_and_a_compare_workspace_opens_in_it() {
    let mut h = library("template", 1.0);
    run(&mut h, "workspace.new", json!(null));
    h.run();
    let picker = run(&mut h, "dialog.current", json!(null));
    let option = picker["options"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["value"] == json!("helios.compare"))
        .unwrap_or_else(|| panic!("Compare is offered: {picker}"));
    assert_eq!(option["label"], json!("Compare"));
    // The template's library says the workspace opens in Compare.
    let mut h = library("template-opened", 1.0);
    let compare = helios_gui::templates::find("helios.compare").unwrap();
    h.state_mut()
        .apply_template_library(compare.template.library.as_ref());
    h.run();
    h.run();
    assert_eq!(place(&h), "helios.comparison");
    // No photos chosen: the selection's three are compared.
    assert!(h.state().comparison().photos().is_empty());
    let layout = h.state().layout();
    assert_eq!(
        layout.area_of(&egui_pop::model::ids::PanelId::new("helios.compare").unwrap()),
        Some(egui_pop::model::panels::Area::Center)
    );
}

/// The Library's grid is back: out of the Compare place, the library's
/// grid shown and the Compare panel no longer in the centre.
fn assert_on_grid(h: &Harness<'_, Shell>, how: &str) {
    use egui_pop::model::ids::PanelId;
    use egui_pop::model::panels::Area;
    assert_ne!(place(h), "helios.comparison", "{how} leaves Compare");
    let layout = h.state().layout();
    assert!(
        layout
            .area_of(&PanelId::new("helios.vault").unwrap())
            .is_some(),
        "{how}: the grid is shown"
    );
    assert_ne!(
        layout.area_of(&PanelId::new("helios.compare").unwrap()),
        Some(Area::Center),
        "{how}: Compare no longer takes the centre"
    );
}

/// Enters Compare from the gallery bar, two photos selected, as a user.
fn enter_from_the_bar(h: &mut Harness<'_, Shell>) {
    h.state().library_mut().select_ids(&names()[..2]);
    run(h, "view.library", json!(null));
    h.run();
    assert_eq!(place(h), "helios.library");
    h.get_by_role_and_label(Role::Button, "Compare").click();
    h.run();
    h.run();
    assert_eq!(place(h), "helios.comparison");
    assert_eq!(h.state().comparison().photos(), ["a", "b"]);
}

#[test]
fn compare_is_left_every_way_a_user_tries() {
    let mut h = library("way-out", 1.0);
    // Escape, through the keymap.
    enter_from_the_bar(&mut h);
    h.key_press(Key::Escape);
    h.run();
    h.run();
    assert_on_grid(&h, "Escape");
    assert_eq!(place(&h), "helios.library", "back where it was entered");
    // Compare again: a toggle (its command, as its key C runs it).
    enter_from_the_bar(&mut h);
    run(&mut h, "library.compare", json!(null));
    h.run();
    h.run();
    assert_on_grid(&h, "Compare again");
    // The Compare view's own way back.
    enter_from_the_bar(&mut h);
    h.get_by_role_and_label(Role::Button, "Back to grid")
        .click();
    h.run();
    h.run();
    assert_on_grid(&h, "Back to grid");
    // Closing the Compare panel.
    enter_from_the_bar(&mut h);
    run(
        &mut h,
        "workbench.panel.close",
        json!({ "panel": "helios.compare" }),
    );
    h.run();
    h.run();
    assert_on_grid(&h, "Closing the Compare panel");
    // The context stack's back.
    enter_from_the_bar(&mut h);
    run(&mut h, "nav.back", json!(null));
    h.run();
    h.run();
    assert_on_grid(&h, "Back");
    // Choosing the grid.
    enter_from_the_bar(&mut h);
    run(&mut h, "view.library", json!(null));
    h.run();
    assert_on_grid(&h, "The grid chosen");
}

#[test]
fn a_workspace_reopened_on_a_comparison_is_left_the_same_way() {
    let mut h = library("reopened", 1.0);
    let compare = helios_gui::templates::find("helios.compare").unwrap();
    h.state_mut()
        .apply_template_library(compare.template.library.as_ref());
    h.run();
    h.run();
    assert_eq!(place(&h), "helios.comparison");
    h.key_press(Key::Escape);
    h.run();
    h.run();
    assert_on_grid(&h, "Escape in a reopened comparison");
}

/// Three photos of distinct colours, their large thumbnails cached.
fn shown_in_colour(h: &mut Harness<'static, Shell>) -> helios_gui::thumbnails::Loader {
    shown_in_colour_for(h, &PHOTOS)
}

/// [`shown_in_colour`], waiting for the large thumbnails of `shown`
/// alone (the photos the views ask for).
fn shown_in_colour_for(
    h: &mut Harness<'static, Shell>,
    shown: &[&str],
) -> helios_gui::thumbnails::Loader {
    let dir = std::env::temp_dir().join(format!("helios-gui-compare-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cache = Arc::new(ThumbCache::open(&dir.join("thumbs"), 1 << 30).unwrap());
    for (n, id) in PHOTOS.iter().enumerate() {
        let (w, hgt) = (helios_thumbs::LARGE, 683);
        let shade = [[170, 90, 60], [70, 140, 90], [60, 100, 170]][n];
        let pixels = (0..w * hgt)
            .flat_map(|p| {
                let x = (p % w) * 60 / w;
                shade.map(|c: u32| (c + x) as u8)
            })
            .collect();
        let large = helios_thumbs::Rgb8 {
            width: w,
            height: hgt,
            pixels,
        };
        cache
            .put(&ThumbKey::preview(*id), helios_thumbs::LARGE, &large)
            .unwrap();
    }
    let loader = helios_gui::thumbnails::start(
        h.state(),
        Some(cache),
        helios_gui::thumbnails::Files::new(&[]),
    );
    wait_large(h, shown);
    loader
}

/// Steps until the large thumbnails of `shown` are received.
fn wait_large(h: &mut Harness<'static, Shell>, shown: &[&str]) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        h.step();
        if shown
            .iter()
            .all(|id| h.state().library().large_thumbnail(id).is_some())
        {
            break;
        }
        assert!(Instant::now() < deadline, "the large entries within 30 s");
        std::thread::sleep(Duration::from_millis(20));
    }
    h.run();
}

#[test]
fn compare_snapshots() {
    let mut results = egui_kittest::SnapshotResults::new();
    for scale in [1.0, 2.0] {
        let mut h = library(&format!("shots-{scale}"), scale);
        run(&mut h, "library.compare", json!(null));
        h.run();
        let loader = shown_in_colour(&mut h);
        // The second photo active, rated, picked.
        run(&mut h, "compare.next", json!(null));
        run(&mut h, "vault.rate.3", json!(null));
        run(&mut h, "vault.flag.pick", json!(null));
        h.run();
        let name = format!("compare-three-pop-dark-{}x", scale as u32);
        results.add(h.try_body_shot(&name));
        if scale == 1.0 {
            // Zoomed, synchronised: every photo shows the same detail.
            zoom_over(&mut h, "IMG_0001.jpg", 2.5);
            results.add(h.try_body_shot("compare-zoomed-pop-dark-1x"));
        }
        drop(loader);
    }
}

/// What the gallery (and the filmstrip, which draws it) holds: its
/// selection and the photo under its cursor.
fn gallery(h: &Harness<'_, Shell>) -> (Vec<String>, Option<String>) {
    let lib = h.state().library();
    let cursor = lib.selected().map(|i| lib.entries[i].id.clone());
    (lib.selection(), cursor)
}

/// Inside Compare as a user culls: the arrow keys move the active
/// photo, a key rates it, its pane is marked best and the best kept,
/// then Escape leaves.
fn cull_in_compare(h: &mut Harness<'_, Shell>) {
    run(h, "helios.compare.focus", json!(null));
    h.run();
    h.key_press(Key::ArrowRight);
    h.run();
    h.run();
    h.key_press(Key::Num4);
    h.run();
    let active = h.state().comparison().photos()[1].clone();
    assert_eq!(rating(h, &active), 4, "the key rates the active photo");
    h.get_all_by_role_and_label(Role::CheckBox, "Best of the comparison")
        .nth(1)
        .expect("each pane has its best marker")
        .click();
    h.run();
    assert_eq!(h.state().comparison().best(), Some(active.as_str()));
    h.get_by_role_and_label(Role::Button, "Keep the best: pick it, reject the others")
        .click();
    h.run();
    h.run();
    run(h, "helios.compare.focus", json!(null));
    h.run();
    h.key_press(Key::Escape);
    h.run();
    h.run();
    assert_on_grid(h, "Escape");
}

/// The owner's example: browsing the filmstrip to a photo, comparing two
/// others, culling them in Compare and leaving it moves neither the
/// filmstrip's cursor nor its selection; Compare keeps its own active
/// photo.
#[test]
fn compare_leaves_the_galleries_cursor_and_selection_alone() {
    const SIX: [&str; 6] = ["a", "b", "c", "d", "e", "f"];
    let dir = temp("own-cursor");
    let mut shell = Shell::builder(helios_panels(), Some(dir.join("ui")))
        .workspace(&dir.join("photos"))
        .build();
    shell.load_layout().unwrap();
    shell.set_library(
        SIX.iter()
            .enumerate()
            .map(|(n, id)| Entry {
                id: (*id).into(),
                name: format!("IMG_000{}.jpg", n + 1),
                ..Entry::default()
            })
            .collect(),
    );
    let mut h = headless::harness_at(shell, vec2(1280.0, 800.0), 1.0);
    h.run();
    // Browsing the filmstrip to the fourth photo, with its keys.
    run(&mut h, "helios.filmstrip.focus", json!(null));
    h.run();
    h.key_press(Key::ArrowRight);
    h.run();
    for _ in 0..3 {
        h.key_press(Key::ArrowRight);
        h.run();
    }
    let browsing = gallery(&h);
    assert_eq!(
        browsing.1.as_deref(),
        Some("d"),
        "browsed to d: {browsing:?}"
    );
    // Two other photos compared, by their ids: the cursor stays on d.
    run(&mut h, "library.compare", json!({ "images": ["a", "b"] }));
    h.run();
    h.run();
    assert_eq!(place(&h), "helios.comparison");
    assert_eq!(gallery(&h), browsing, "entering Compare");
    cull_in_compare(&mut h);
    assert_eq!(
        gallery(&h),
        browsing,
        "after culling in Compare and leaving it"
    );
    // Two photos selected, compared from the gallery bar's button.
    h.state()
        .library_mut()
        .select_ids(&["e".to_string(), "f".to_string()]);
    h.run();
    let selected = gallery(&h);
    h.get_by_role_and_label(Role::Button, "Compare").click();
    h.run();
    h.run();
    assert_eq!(h.state().comparison().photos(), ["e", "f"]);
    assert_eq!(gallery(&h), selected, "entering Compare");
    cull_in_compare(&mut h);
    assert_eq!(
        gallery(&h),
        selected,
        "after culling in Compare and leaving it"
    );
}

/// Six photos, the filmstrip browsed to d with its keys: a gallery with
/// a cursor of its own.
fn six_browsed_to_d(name: &str) -> Harness<'static, Shell> {
    const SIX: [&str; 6] = ["a", "b", "c", "d", "e", "f"];
    let dir = temp(name);
    let mut shell = Shell::builder(helios_panels(), Some(dir.join("ui")))
        .workspace(&dir.join("photos"))
        .build();
    shell.load_layout().unwrap();
    shell.set_library(
        SIX.iter()
            .enumerate()
            .map(|(n, id)| Entry {
                id: (*id).into(),
                name: format!("IMG_000{}.jpg", n + 1),
                ..Entry::default()
            })
            .collect(),
    );
    let mut h = headless::harness_at(shell, vec2(1280.0, 800.0), 1.0);
    h.run();
    run(&mut h, "helios.filmstrip.focus", json!(null));
    h.run();
    for _ in 0..4 {
        h.key_press(Key::ArrowRight);
        h.run();
    }
    assert_eq!(gallery(&h).1.as_deref(), Some("d"), "browsed to d");
    h
}

/// A command's answer, run as the user: the shell queues it for its
/// frame, then its history has the result.
fn answer(h: &mut Harness<'static, Shell>, id: &str, args: Value) -> Result<Value, String> {
    let out = h.state_mut().run(id, args, Origin::User);
    h.run();
    match out {
        Ok(v) if v == json!({ "queued": true }) => {
            h.state()
                .history()
                .into_iter()
                .rev()
                .find(|r| r.id == id)
                .unwrap_or_else(|| panic!("{id} never ran"))
                .result
        }
        other => other,
    }
}

/// The answer of a command that must succeed.
fn ok(h: &mut Harness<'static, Shell>, id: &str, args: Value) -> Value {
    answer(h, id, args).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn compared(h: &Harness<'_, Shell>) -> Vec<String> {
    h.state().comparison().photos().to_vec()
}

/// The comparison is a list of its own: photos go in (`compare.add`,
/// the filmstrip's "Add to comparison") and out (`compare.remove`,
/// Delete on the Compare panel), it is replaced (`compare.set`) and
/// emptied (`compare.clear`), its active photo read and chosen
/// (`compare.active`); the gallery's selection and cursor never move,
/// and the workspace's place names the photos compared.
#[test]
fn the_comparison_is_a_list_edited_by_command_menu_and_delete() {
    let mut h = six_browsed_to_d("list");
    let browsing = gallery(&h);
    // Nothing to add to before a comparison is open.
    let refused = answer(&mut h, "compare.add", json!({ "images": ["a"] }));
    assert!(refused.is_err(), "{refused:?}");
    run(&mut h, "library.compare", json!({ "images": ["a", "b"] }));
    h.run();
    h.run();
    // Added by command, after those compared; one already there is not
    // added twice. The active photo stays the first.
    let added = ok(&mut h, "compare.add", json!({ "images": ["c", "a"] }));
    h.run();
    assert_eq!(added["added"], json!(["c"]));
    assert_eq!(compared(&h), ["a", "b", "c"]);
    assert_eq!(gallery(&h), browsing, "after compare.add");
    // The Compare place names them: the workspace keeps the list.
    assert_eq!(place(&h), "helios.comparison");
    assert_eq!(
        helios_gui::contexts::compared(h.state().app().handle()),
        Some(compared(&h))
    );
    // The active photo chosen by an agent, then read.
    ok(&mut h, "compare.active", json!({ "image": "b" }));
    let active = ok(&mut h, "compare.active", json!({}));
    assert_eq!(active["active"], "b");
    assert_eq!(active["images"], json!(["a", "b", "c"]));
    // From the filmstrip's context menu, on the gallery's selection.
    h.state().library_mut().select_ids(&["e".to_string()]);
    h.run();
    let selected = gallery(&h);
    h.query_all_by(|n| {
        n.role() == Role::Button && n.label().is_some_and(|l| l.contains("IMG_0005.jpg"))
    })
    .next()
    .expect("e's cell in the filmstrip")
    .click_secondary();
    for _ in 0..3 {
        h.run();
    }
    h.get_by_label("Add to comparison").click();
    for _ in 0..3 {
        h.run();
    }
    assert_eq!(compared(&h), ["a", "b", "c", "e"]);
    assert_eq!(gallery(&h), selected, "after Add to comparison");
    // The active photo b kept through the edits; Delete on the Compare
    // panel takes it out, the next one active.
    run(&mut h, "helios.compare.focus", json!(null));
    h.run();
    h.key_press(Key::Delete);
    h.run();
    h.run();
    assert_eq!(compared(&h), ["a", "c", "e"]);
    assert_eq!(
        h.state().library().entries.len(),
        6,
        "Delete in Compare removes nothing from the Library"
    );
    assert_eq!(
        ok(&mut h, "compare.active", json!({}))["active"],
        "c",
        "the next photo takes the active one's place"
    );
    // Taken out by command; the list may come down to one photo.
    let removed = ok(&mut h, "compare.remove", json!({ "images": ["a", "e"] }));
    h.run();
    assert_eq!(removed["removed"], json!(["a", "e"]));
    assert_eq!(compared(&h), ["c"]);
    assert_eq!(place(&h), "helios.comparison", "still in Compare");
    // Replaced, then emptied: Compare is left, back to the grid.
    ok(&mut h, "compare.set", json!({ "images": ["f", "d"] }));
    h.run();
    assert_eq!(compared(&h), ["f", "d"]);
    ok(&mut h, "compare.clear", json!(null));
    h.run();
    h.run();
    assert_ne!(place(&h), "helios.comparison");
    assert!(compared(&h).is_empty());
    assert_eq!(gallery(&h), selected, "after every edit");
    // compare.set enters Compare when it is not shown.
    ok(&mut h, "compare.set", json!({ "images": ["a", "b"] }));
    h.run();
    assert_eq!(place(&h), "helios.comparison");
    assert_eq!(compared(&h), ["a", "b"]);
    assert_eq!(gallery(&h), selected, "after compare.set");
}

/// A fresh profile's Compare layout shows the culling strip under
/// Compare (found by its accesskit name), linked to the main view, the
/// Filmstrip a tab beside it.
#[test]
fn a_fresh_profiles_compare_shows_the_culling_strip() {
    let mut h = library("fresh-strip", 1.0);
    assert!(
        h.query_by_label("Culling filmstrip").is_none(),
        "no strip in the library"
    );
    run(&mut h, "library.compare", json!({ "images": ["c", "a"] }));
    h.run();
    assert_eq!(place(&h), "helios.comparison");
    assert!(
        h.query_by_label("Culling filmstrip").is_some(),
        "the strip under Compare"
    );
    let app = h.state().app().handle().clone();
    let strips = helios_gui::library_views::open_strips(&app);
    assert_eq!(strips, [helios_gui::library_views::DEFAULT_STRIP]);
    let id = egui_pop::model::ids::PanelId::new(&strips[0]).unwrap();
    assert_eq!(app.instance_payload(&id)["link"], "main");
}

/// A press on the filmstrip's cell named `name`, moved a few pixels (as a
/// mouse or a touchpad moves during a click), then let go.
fn click_cell(h: &mut Harness<'_, Shell>, name: &str) {
    // A cell's name is the photo's, its badges after it.
    let at = h
        .query_all_by_label_contains(name)
        .find(|n| n.accesskit_node().role() == Role::Button)
        .unwrap_or_else(|| panic!("no cell named {name}"))
        .rect()
        .center();
    h.event(egui::Event::PointerMoved(at));
    h.event(egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
    let to = at + vec2(3.0, -2.0);
    h.event(egui::Event::PointerMoved(to));
    h.step();
    h.event(egui::Event::PointerButton {
        pos: to,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run();
    h.run();
}

/// The photos each Library write targets, as the bus hears them.
fn writes_heard(h: &Harness<'_, Shell>) -> Arc<std::sync::Mutex<Vec<Vec<String>>>> {
    use egui_pop::api::bus::bus_contract::ListenOpts;
    let heard: Arc<std::sync::Mutex<Vec<Vec<String>>>> = Arc::default();
    let said = heard.clone();
    let bus = h.state().app().handle().bus();
    helios_gui::library_write::declare(&*bus);
    bus.listen_local::<helios_gui::library_write::LibraryWrite>(
        "test.writes",
        ListenOpts::new().owner("test"),
        move |w, ()| {
            if let Some((_, ids)) = w.targets() {
                said.lock().unwrap().push(ids.to_vec());
            }
            Ok(())
        },
    )
    .unwrap();
    heard
}

/// The owner's case: Compare holds one photo while the user clicks
/// another in the filmstrip, with a few pixels of motion, and turns it. The click selects it, the turn goes to it (not to the
/// photo Compare holds), and shown in Compare it is the one drawn, by
/// its name and its pixels.
#[test]
fn a_rotate_after_a_click_in_the_library_turns_the_photo_clicked() {
    let mut h = library("write-target", 1.0);
    let heard = writes_heard(&h);
    let rotate = |h: &mut Harness<'_, Shell>| {
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::CloseBracket);
        h.run();
        h.run();
    };
    run(&mut h, "compare.set", json!({ "images": ["a", "b"] }));
    h.run();
    let _loader = shown_in_colour_for(&mut h, &["a", "b"]);
    assert_eq!(place(&h), "helios.comparison");
    // Working in Compare: the key turns its active photo.
    rotate(&mut h);
    assert_eq!(heard.lock().unwrap().pop(), Some(vec!["a".to_string()]));
    // A click on the third photo in the filmstrip selects it ...
    click_cell(&mut h, "IMG_0003.jpg");
    assert_eq!(h.state().library().selection(), ["c".to_string()]);
    // ... and Rotate Right (the photo menu's entry, the command the key
    // runs) turns it, Compare still showing a and b.
    run(&mut h, "library.rotateRight", json!(null));
    h.run();
    assert_eq!(
        heard.lock().unwrap().pop(),
        Some(vec!["c".to_string()]),
        "the turn goes to the photo clicked"
    );
    assert_eq!(h.state().comparison().photos(), ["a", "b"]);
    // Shown in Compare, it is the one drawn: its name in the active
    // photo's header and on its pane, its own colour (blue) in the pane.
    let selection = h.state().library().selection();
    run(&mut h, "compare.set", json!({ "images": selection }));
    h.run();
    wait_large(&mut h, &["c"]);
    assert_eq!(h.state().comparison().photos(), ["c"]);
    let pane = h
        .get_by_role_and_label(Role::ListItem, "IMG_0003.jpg")
        .rect();
    assert!(
        h.query_by_role_and_label(Role::ListItem, "IMG_0001.jpg")
            .is_none(),
        "the photo compared before is gone"
    );
    let image = h.render().expect("a painted frame");
    let ppp = h.ctx.pixels_per_point();
    let [r, g, b, _] = image
        .get_pixel(
            (pane.center().x * ppp) as u32,
            (pane.center().y * ppp) as u32,
        )
        .0;
    assert!(
        b > r + 40 && b > g + 20,
        "the pane shows the third photo's blue: {:?}",
        [r, g, b]
    );
}

/// The Library's keys work while the culling strip has the focus (the
/// Compare place): Ctrl+] turns the photo selected in it and 3 rates it,
/// never Compare's active photo; the arrows move its cursor one photo
/// at a time.
#[test]
fn the_library_keys_work_in_the_culling_strip() {
    let mut h = library("strip-keys", 1.0);
    let heard = writes_heard(&h);
    run(&mut h, "compare.set", json!({ "images": ["a", "b"] }));
    h.run();
    assert_eq!(place(&h), "helios.comparison");
    let app = h.state().app().handle().clone();
    let strips = helios_gui::library_views::open_strips(&app);
    assert_eq!(strips, [helios_gui::library_views::DEFAULT_STRIP]);
    // A click on the third photo in the strip selects it, and the strip
    // has the keys.
    click_cell(&mut h, "IMG_0003.jpg");
    app.focus_panel(&egui_pop::model::ids::PanelId::new(&strips[0]).unwrap());
    h.run();
    assert_eq!(
        app.context().get("focusedPanel").to_string(),
        strips[0],
        "the strip focused"
    );
    let strip = |h: &mut Harness<'static, Shell>| {
        let out = ok(h, "library.view.selection", json!({ "view": strips[0] }));
        (out["selection"].clone(), out["cursor"].clone())
    };
    assert_eq!(strip(&mut h), (json!(["c"]), json!("c")));
    // Ctrl+] turns it, once.
    heard.lock().unwrap().clear();
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::CloseBracket);
    h.run();
    h.run();
    assert_eq!(
        *heard.lock().unwrap(),
        [vec!["c".to_string()]],
        "one turn, of the photo selected in the strip"
    );
    // 3 rates it.
    h.key_press(Key::Num3);
    h.run();
    h.run();
    assert_eq!(rating(&h, "c"), 3, "the photo selected in the strip rated");
    assert_eq!(rating(&h, "a"), 0, "not Compare's active photo");
    // The arrows move the strip's cursor one photo at a time.
    h.key_press(Key::ArrowLeft);
    h.run();
    h.run();
    assert_eq!(strip(&mut h).1, json!("b"), "one photo back");
    assert_eq!(h.state().comparison().photos(), ["a", "b"]);
}
