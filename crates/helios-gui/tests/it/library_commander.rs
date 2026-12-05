//! The Library as a file commander, slice 3 (`docs/design/library.md`,
//! section 8): the grid's list mode with its columns (a small
//! thumbnail, the name, the date taken, the rating, the labels, the file
//! type, the size, the camera, the path), sorted from a header that says
//! its order, set over the bus (`library.view.set`), the selection the
//! grid's; the Compare panes template, two grids side by side each with
//! its own scope, Explore driving the main one, photos dragged from a
//! pane onto an album added through the album's command; and the
//! Browse template.

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use egui_pop::model::ids::PanelId;
use helios_gui::library::explorer::Explorer;
use helios_gui::library::{Entry, MAIN_GALLERY};
use helios_gui::library_views::{SECOND_PANE, SET_COMMAND, open_views};
use helios_gui::{Shell, headless, helios_panels};
use helios_shell::commands::Origin;
use helios_template::ResultsMode;
use serde_json::{Value, json};

/// Three photos with what the list's columns show.
fn entries() -> Vec<Entry> {
    [("a", 3, 2_000_000), ("b", 5, 1_000), ("c", 1, 30_000_000)]
        .iter()
        .map(|&(id, rating, bytes)| Entry {
            id: id.into(),
            name: format!("{id}.jpg"),
            rating,
            bytes: Some(bytes),
            camera_make: Some("Fujifilm".into()),
            camera_model: Some("X-T5".into()),
            labels: vec!["red".into()],
            day: Some("2024-05-01".into()),
            ..Entry::default()
        })
        .collect()
}

fn harness() -> Harness<'static, Shell> {
    let mut shell = Shell::new(helios_panels(), None);
    shell.set_library(entries());
    shell.library_mut().set_files(
        ["a", "b", "c"]
            .iter()
            .map(|id| (id.to_string(), format!("/photos/2024/trip/{id}.jpg").into())),
    );
    let mut h = headless::harness(shell, vec2(1800.0, 1000.0));
    h.run_steps(3);
    h
}

fn agent() -> Origin {
    Origin::Agent("test".into())
}

/// A command's answer: the shell may queue it for its frame, then its
/// history has the result.
fn answer(h: &mut Harness<'static, Shell>, id: &str, args: Value) -> Result<Value, String> {
    let out = h.state_mut().run(id, args, agent());
    h.run_steps(4);
    match out {
        Ok(v) if v.get("queued") == Some(&Value::Bool(true)) => {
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

fn any(h: &Harness<'_, Shell>, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

fn header(h: &Harness<'_, Shell>, label: &str) -> bool {
    h.query_all_by_label_contains(label)
        .any(|n| n.accesskit_node().role() == egui::accesskit::Role::Button)
}

#[test]
fn the_list_shows_its_columns_sorts_from_a_header_and_keeps_the_grid_s_selection() {
    let mut h = harness();
    // The grid the whole centre: room for every column.
    switch(&mut h, helios_gui::BROWSE);
    // The grid first: b selected there.
    h.state().library_mut().select_ids(&["b".to_string()]);
    h.run_steps(3);

    // The list, set over the bus as the view menu sets it.
    let out = answer(&mut h, SET_COMMAND, json!({ "mode": "details" })).unwrap();
    assert_eq!(out["view"], "main");
    assert_eq!(out["mode"], "details");
    assert_eq!(h.state().library().results().mode, ResultsMode::Details);
    for column in [
        "Thumbnail",
        "File name",
        "Capture time",
        "Rating",
        "Labels",
        "Type",
        "File size",
        "Camera",
        "Path",
    ] {
        assert!(header(&h, column), "the {column} column's header");
    }
    assert!(any(&h, "Thumbnail of a.jpg"), "a small thumbnail per row");
    assert!(any(&h, "JPG"), "the file type");
    assert!(any(&h, "2.0 MB"), "the size");
    assert!(any(&h, "Fujifilm X-T5"), "the camera");
    assert!(
        h.query_all_by_label_contains("trip/b.jpg").next().is_some(),
        "the path"
    );
    // The grid's selection, kept in the list.
    assert_eq!(h.state().library().selection(), ["b".to_string()]);

    // A click on the File name header sorts by name, up; its header says
    // so (the arrow's words for screen readers).
    h.query_all_by_label("File name")
        .find(|n| n.accesskit_node().role() == egui::accesskit::Role::Button)
        .expect("the File name header")
        .click();
    h.run_steps(4);
    assert_eq!(
        h.state().library().gallery_sort(),
        helios_vault::Order::asc(helios_vault::Sort::Name)
    );
    assert!(any(&h, "File name, sorted ascending"));
    // Again: down.
    h.query_all_by_label("File name, sorted ascending")
        .next()
        .unwrap()
        .click();
    h.run_steps(4);
    assert!(any(&h, "File name, sorted descending"));

    // Sorted over the bus: the header follows, the answer says it.
    let out = answer(&mut h, SET_COMMAND, json!({ "sort": "-rating" })).unwrap();
    assert_eq!(out["sort"], json!({ "by": "rating", "descending": true }));
    assert!(any(&h, "Rating, sorted descending"));
    assert!(!any(&h, "File name, sorted descending"));

    // A row clicked in the list, then back to the grid: the selection
    // followed.
    h.query_all_by_label("c.jpg")
        .find(|n| n.accesskit_node().role() == egui::accesskit::Role::Button)
        .expect("c's row")
        .click();
    h.run_steps(3);
    answer(&mut h, SET_COMMAND, json!({ "mode": "thumbnails" })).unwrap();
    assert_eq!(h.state().library().results().mode, ResultsMode::Thumbnails);
    assert_eq!(h.state().library().selection(), ["c".to_string()]);

    // Kept: the mode the user set is the view's, for the workspace.
    answer(&mut h, SET_COMMAND, json!({ "mode": "list" })).unwrap();
    let changes = h.state().library_mut().take_results_changes();
    assert!(
        changes
            .iter()
            .any(|(g, r)| g == MAIN_GALLERY && r.mode == ResultsMode::List),
        "{changes:?}"
    );
    // A wrong mode, view or sort is refused, nothing changed.
    assert!(answer(&mut h, SET_COMMAND, json!({ "mode": "tiles" })).is_err());
    assert!(answer(&mut h, SET_COMMAND, json!({ "view": "helios.vault#9" })).is_err());
    assert!(answer(&mut h, SET_COMMAND, json!({ "sort": 3 })).is_err());
    assert_eq!(h.state().library().results().mode, ResultsMode::List);
}

/// The arrangements offered, the templates among them.
fn templates(h: &Harness<'_, Shell>) -> Vec<String> {
    egui_pop::api::arrangements::names(h.state().app().handle())
}

/// Switches to the arrangement `name`, as Window > Studio does.
fn switch(h: &mut Harness<'static, Shell>, name: &str) {
    let app = h.state().app().handle().clone();
    assert!(
        egui_pop::api::arrangements::switch(&app, name).ok(),
        "{name}"
    );
    h.run_steps(4);
}

/// Whether the panel `id` is in the layout (docked or floating).
fn is_open(h: &Harness<'_, Shell>, id: &str) -> bool {
    let layout = h.state().layout();
    let p = PanelId::new(id).unwrap();
    layout.area_of(&p).is_some() || layout.floating_of(&p).is_some()
}

#[test]
fn the_commander_browse_and_compare_panes_templates_are_listed() {
    let h = harness();
    let names = templates(&h);
    for name in [
        helios_gui::COMMANDER,
        helios_gui::BROWSE,
        helios_gui::PANES,
        helios_template::contexts::COMPARISON_ARRANGEMENT,
    ] {
        assert!(names.iter().any(|n| n == name), "{name} in {names:?}");
    }
}

#[test]
fn compare_panes_opens_two_grids_each_with_its_scope_explore_driving_the_main_one() {
    let mut h = harness();
    switch(&mut h, helios_gui::PANES);
    let app = h.state().app().handle().clone();
    assert!(is_open(&h, "helios.vault"));
    assert_eq!(open_views(&app), vec![SECOND_PANE.to_string()]);
    assert_eq!(
        app.instance_payload(&PanelId::new(SECOND_PANE).unwrap())["pane"],
        true
    );
    assert!(is_open(&h, helios_gui::library::EXPLORE_PANEL));

    // Two scopes: the second pane's filter leaves the main grid's.
    h.state()
        .library_mut()
        .with_gallery(SECOND_PANE, |l| l.show_ids(&["b".to_string()]));
    h.run_steps(3);
    let shown =
        |h: &Harness<'_, Shell>, g: &str| h.state().library_mut().with_gallery(g, |l| l.shown());
    assert_eq!(shown(&h, SECOND_PANE), ["b"]);
    assert_eq!(shown(&h, MAIN_GALLERY).len(), 3);

    // The main pane is in use until the second is worked in.
    assert_eq!(h.state().library().pane(), MAIN_GALLERY);
    h.query_all_by_label_contains("b.jpg")
        .filter(|n| n.accesskit_node().role() == egui::accesskit::Role::Button)
        .max_by(|x, y| x.rect().left().total_cmp(&y.rect().left()))
        .expect("b in the second pane, on the right")
        .click();
    h.run_steps(4);
    assert_eq!(h.state().library().pane(), SECOND_PANE);
    // Explore by dates in both panes.
    for g in [MAIN_GALLERY, SECOND_PANE] {
        h.state()
            .library_mut()
            .with_gallery(g, |l| l.set_explorer(Explorer::Dates));
    }
    h.run_steps(3);
    // A click on Explore's year browses the main grid, Explore being
    // its topology's navigator: the second pane, its own topology, keeps
    // its scope, and the main grid becomes the pane in use.
    let explore = h
        .state()
        .target_rect(helios_gui::library::EXPLORE_PANEL)
        .expect("Explore drawn");
    let year = h
        .query_all_by_label_contains("2024")
        .filter(|n| explore.contains(n.rect().center()))
        .max_by(|x, y| x.rect().width().total_cmp(&y.rect().width()))
        .map(|n| {
            (
                n.rect().center(),
                format!(
                    "{:?} {:?}",
                    n.accesskit_node().role(),
                    n.accesskit_node().label()
                ),
            )
        })
        .expect("Explore's year");
    h.hover_at(year.0);
    h.run_steps(2);
    h.event(egui::Event::PointerButton {
        pos: year.0,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.event(egui::Event::PointerButton {
        pos: year.0,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(4);
    let browsed = h
        .state()
        .history()
        .into_iter()
        .rev()
        .find(|r| r.id == helios_gui::library::BROWSE_COMMAND)
        .unwrap_or_else(|| panic!("Explore's click on {} ran library.browse", year.1));
    assert_eq!(browsed.args["gallery"], MAIN_GALLERY, "{:?}", browsed.args);
    assert_eq!(shown(&h, MAIN_GALLERY).len(), 3);
    assert_eq!(shown(&h, SECOND_PANE), ["b"]);
    assert_eq!(h.state().library().pane(), MAIN_GALLERY);
    // The main pane worked in again: in use.
    let main = h
        .state()
        .target_rect("helios.vault")
        .expect("the main pane");
    let a = h
        .query_all_by_label_contains("a.jpg")
        .filter(|n| {
            n.accesskit_node().role() == egui::accesskit::Role::Button
                && main.contains(n.rect().center())
        })
        .map(|n| n.rect().center())
        .next()
        .expect("a in the main pane");
    h.hover_at(a);
    h.run_steps(2);
    h.event(egui::Event::PointerButton {
        pos: a,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.event(egui::Event::PointerButton {
        pos: a,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(4);
    assert_eq!(h.state().library().pane(), MAIN_GALLERY);

    // The second pane's list mode is its own, kept with it.
    answer(
        &mut h,
        SET_COMMAND,
        json!({ "view": SECOND_PANE, "mode": "details" }),
    )
    .unwrap();
    h.run_steps(3);
    assert_eq!(
        app.instance_payload(&PanelId::new(SECOND_PANE).unwrap())["results"]["mode"],
        "details"
    );
    assert_eq!(h.state().library().results().mode, ResultsMode::Thumbnails);

    // Browse: the grid and the Photo details alone.
    switch(&mut h, helios_gui::BROWSE);
    assert!(is_open(&h, "helios.vault"));
    assert!(is_open(&h, helios_gui::library::DETAILS_PANEL));
    assert!(!is_open(&h, helios_gui::library::EXPLORE_PANEL));
    assert!(!is_open(&h, SECOND_PANE));
}

#[test]
fn photos_dragged_from_a_pane_onto_an_album_of_explore_are_added_by_its_command() {
    let mut h = harness();
    switch(&mut h, helios_gui::PANES);
    h.state()
        .library_mut()
        .set_albums(vec![helios_vault::collections::Album {
            kind: helios_vault::collections::ALBUM,
            id: "trip".into(),
            name: "Trip".into(),
            images: Vec::new(),
            rules: None,
            set: None,
            count: None,
        }]);
    // Albums in Explore, whichever pane it follows.
    for g in [MAIN_GALLERY, SECOND_PANE] {
        h.state()
            .library_mut()
            .with_gallery(g, |l| l.set_explorer(Explorer::Albums));
    }
    h.run_steps(3);
    // From the second pane (the rightmost c.jpg) onto the album's row.
    let from = h
        .query_all_by_label_contains("c.jpg")
        .filter(|n| n.accesskit_node().role() == egui::accesskit::Role::Button)
        .max_by(|x, y| x.rect().left().total_cmp(&y.rect().left()))
        .expect("c in the second pane")
        .rect()
        .center();
    let to = h
        .query_all_by_label_contains("Trip")
        .next()
        .expect("the album's row in Explore")
        .rect()
        .center();
    h.drag_at(from);
    h.run_steps(2);
    for i in 1..=6 {
        h.hover_at(from + (to - from) * (i as f32 / 6.0));
        h.run_steps(2);
    }
    assert_eq!(
        h.state().library().drop_hover(),
        Some((helios_gui::library::DropOn::Album("trip".into()), true)),
        "over the album, carrying c from {from:?} to {to:?}"
    );
    h.drop_at(to);
    h.run_steps(4);
    let added = h
        .state()
        .history()
        .into_iter()
        .rev()
        .find(|r| r.id == "library.collection.add")
        .expect("the album's command ran");
    assert_eq!(added.args, json!({ "id": "trip", "images": ["c"] }));
}

/// A header of the details found by its accessible name inside the pane
/// `panel` (its target's rect), clicked.
fn click_header_in(h: &mut Harness<'static, Shell>, panel: &str, label: &str) {
    let rect = h.state().target_rect(panel).expect("the pane drawn");
    let at = h
        .query_all_by_label(label)
        .filter(|n| {
            n.accesskit_node().role() == egui::accesskit::Role::Button
                && rect.contains(n.rect().center())
        })
        .map(|n| n.rect().center())
        .next()
        .unwrap_or_else(|| panic!("the {label} header in {panel}"));
    h.hover_at(at);
    h.run_steps(2);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.run_steps(4);
}

/// Whether the pane `panel` shows a node named `label`.
fn shows_in(h: &Harness<'_, Shell>, panel: &str, label: &str) -> bool {
    let Ok(rect) = h.state().target_rect(panel) else {
        return false;
    };
    h.query_all_by_label(label)
        .any(|n| rect.contains(n.rect().center()))
}

#[test]
fn each_compare_pane_keeps_its_own_sort_through_a_save_and_a_reload() {
    let mut h = harness();
    switch(&mut h, helios_gui::PANES);
    for pane in ["main", SECOND_PANE] {
        answer(
            &mut h,
            SET_COMMAND,
            json!({ "pane": pane, "mode": "details" }),
        )
        .unwrap();
    }
    h.run_steps(3);
    let shown =
        |h: &Harness<'_, Shell>, g: &str| h.state().library_mut().with_gallery(g, |l| l.shown());

    // The main pane by name, down (two clicks on its header).
    click_header_in(&mut h, "helios.vault", "File name");
    click_header_in(&mut h, "helios.vault", "File name, sorted ascending");
    // The second pane by rating, up: the main pane left as it is.
    click_header_in(&mut h, SECOND_PANE, "Rating");
    assert_eq!(shown(&h, MAIN_GALLERY), ["c", "b", "a"]);
    assert_eq!(shown(&h, SECOND_PANE), ["c", "a", "b"]);
    assert!(shows_in(&h, "helios.vault", "File name, sorted descending"));
    assert!(!shows_in(&h, "helios.vault", "Rating, sorted ascending"));
    assert!(shows_in(&h, SECOND_PANE, "Rating, sorted ascending"));
    assert!(!shows_in(&h, SECOND_PANE, "File name, sorted descending"));
    // The library's own sort (the read order) is untouched.
    assert_eq!(
        h.state().library().sort(),
        helios_gui::library::DEFAULT_SORT
    );
    // Each kept in its pane's state, in the layout.
    let app = h.state().app().handle().clone();
    let kept = |id: &str| app.instance_payload(&PanelId::new(id).unwrap())["sort"].clone();
    assert_eq!(
        kept("helios.vault"),
        json!({ "by": "name", "descending": true })
    );
    assert_eq!(kept(SECOND_PANE), json!({ "by": "rating" }));

    // Saved and read back: each pane sorted as it was.
    let saved = app.layout().to_json();
    drop(h);
    let mut shell = Shell::new(helios_panels(), None);
    shell.set_library(entries());
    shell.set_layout(egui_pop::model::layout::Layout::from_json(&saved).unwrap());
    let mut h = headless::harness(shell, vec2(1800.0, 1000.0));
    h.run_steps(4);
    assert_eq!(shown(&h, MAIN_GALLERY), ["c", "b", "a"]);
    assert_eq!(shown(&h, SECOND_PANE), ["c", "a", "b"]);
    // The second pane's mode came back with it: its header says its sort.
    assert!(shows_in(&h, SECOND_PANE, "Rating, sorted ascending"));

    // `view`, the pane's older name, still names it.
    let out = answer(
        &mut h,
        SET_COMMAND,
        json!({ "view": SECOND_PANE, "sort": "size" }),
    )
    .unwrap();
    assert_eq!(out["sort"], json!({ "by": "size", "descending": false }));
    assert_eq!(shown(&h, SECOND_PANE), ["b", "a", "c"]);
    assert_eq!(shown(&h, MAIN_GALLERY), ["c", "b", "a"]);
    // Two panes named at once: refused.
    assert!(
        answer(
            &mut h,
            SET_COMMAND,
            json!({ "pane": "main", "view": SECOND_PANE })
        )
        .is_err()
    );
}

/// A plain click at `at`, as the pointer makes it.
fn click_at(h: &mut Harness<'static, Shell>, at: egui::Pos2) {
    h.hover_at(at);
    h.run_steps(2);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.run_steps(4);
}

/// The centre of the photo cell `name` inside the pane `panel`.
fn cell_in(h: &Harness<'_, Shell>, panel: &str, name: &str) -> egui::Pos2 {
    let rect = h.state().target_rect(panel).expect("the pane drawn");
    h.query_all_by_label_contains(name)
        .filter(|n| {
            n.accesskit_node().role() == egui::accesskit::Role::Button
                && rect.contains(n.rect().center())
        })
        .map(|n| n.rect().center())
        .next()
        .unwrap_or_else(|| panic!("{name} in {panel}"))
}

#[test]
fn a_click_on_the_grid_s_empty_space_selects_none() {
    let mut h = harness();
    switch(&mut h, helios_gui::BROWSE);
    // a clicked: selected, as before.
    let a = cell_in(&h, "helios.vault", "a.jpg");
    click_at(&mut h, a);
    assert_eq!(h.state().library().selection(), ["a".to_string()]);
    // Below the one row of three photos: no cell there.
    let grid = h.state().target_rect("helios.vault").unwrap();
    let empty = egui::pos2(grid.center().x, grid.max.y - 60.0);
    assert!(
        h.query_all_by_label_contains(".jpg")
            .all(|n| !n.rect().contains(empty)),
        "no photo at {empty:?}"
    );
    click_at(&mut h, empty);
    assert!(
        h.state().library().selection().is_empty(),
        "the empty click selected none"
    );
    let ran = h
        .state()
        .history()
        .into_iter()
        .rev()
        .find(|r| r.id == helios_gui::library::SELECT_NONE_COMMAND)
        .expect("the click ran library.select.none");
    assert_eq!(ran.args["view"], MAIN_GALLERY);
}

/// The panel with the keyboard.
fn focused(h: &Harness<'_, Shell>) -> Option<String> {
    h.state()
        .app()
        .handle()
        .focused_panel()
        .map(|p| p.as_str().to_string())
}

#[test]
fn tab_hands_the_keyboard_to_the_other_pane_and_back() {
    use helios_gui::library::commander::SWITCH_COMMAND;
    let mut h = harness();
    switch(&mut h, helios_gui::PANES);
    let a = cell_in(&h, "helios.vault", "a.jpg");
    click_at(&mut h, a);
    let app = h.state().app().handle().clone();
    app.focus_panel(&PanelId::new("helios.vault").unwrap());
    h.run_steps(3);
    assert_eq!(h.state().library().pane(), MAIN_GALLERY);

    h.key_press(egui::Key::Tab);
    h.run_steps(4);
    assert_eq!(focused(&h).as_deref(), Some(SECOND_PANE));
    assert_eq!(h.state().library().pane(), SECOND_PANE);
    assert!(
        h.state().history().iter().any(|r| r.id == SWITCH_COMMAND),
        "Tab ran {SWITCH_COMMAND}"
    );
    // Again: back to the main pane.
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
    assert_eq!(focused(&h).as_deref(), Some("helios.vault"));
    assert_eq!(h.state().library().pane(), MAIN_GALLERY);
}

#[test]
fn f5_copies_to_the_other_pane_s_album_or_says_why_it_cannot() {
    use helios_gui::library::commander::COPY_COMMAND;
    let mut h = harness();
    // One pane: no other to copy to; said, nothing done.
    switch(&mut h, helios_gui::BROWSE);
    h.state().library_mut().select_ids(&["b".to_string()]);
    let out = answer(&mut h, COPY_COMMAND, json!({})).unwrap();
    assert_eq!(out["done"], false, "{out}");
    assert!(
        out["reason"].as_str().unwrap().contains("No other pane"),
        "{out}"
    );

    switch(&mut h, helios_gui::PANES);
    h.state()
        .library_mut()
        .set_albums(vec![helios_vault::collections::Album {
            kind: helios_vault::collections::ALBUM,
            id: "trip".into(),
            name: "Trip".into(),
            images: Vec::new(),
            rules: None,
            set: None,
            count: None,
        }]);
    // The second pane shows every photo: nowhere to put them, said in a
    // notice, no dialog.
    let b = cell_in(&h, "helios.vault", "b.jpg");
    click_at(&mut h, b);
    let app = h.state().app().handle().clone();
    app.focus_panel(&PanelId::new("helios.vault").unwrap());
    h.run_steps(3);
    h.key_press(egui::Key::F5);
    h.run_steps(4);
    let copy = h
        .state()
        .history()
        .into_iter()
        .rev()
        .find(|r| r.id == COPY_COMMAND)
        .expect("F5 ran the copy");
    let result = copy.result.unwrap();
    assert_eq!(result["done"], false, "{result}");
    assert!(
        h.state().notices().iter().any(|n| n
            .text
            .contains("no album, quick collection or virtual folder")),
        "the reason in a notice"
    );
    assert_eq!(
        h.state().library().entry("b").unwrap().labels,
        ["red"],
        "F5 is not the purple label between two panes"
    );

    // Scoped to the album: F5 adds b there.
    h.state()
        .library_mut()
        .with_gallery(SECOND_PANE, |l| l.set_collection(Some("trip")));
    h.run_steps(3);
    h.key_press(egui::Key::F5);
    h.run_steps(4);
    let copy = h
        .state()
        .history()
        .into_iter()
        .rev()
        .find(|r| r.id == COPY_COMMAND)
        .unwrap();
    let result = copy.result.unwrap();
    assert_eq!(result["done"], true, "{result}");
    assert_eq!(result["to"], json!({ "kind": "album", "id": "trip" }));
    assert_eq!(result["images"], 1);
}

#[test]
fn with_the_darktable_package_f5_stays_purple_and_f7_copies_f8_moves() {
    use helios_gui::library::commander::{COPY_COMMAND, MOVE_COMMAND};
    let mut h = harness();
    answer(
        &mut h,
        "keymap.package",
        json!({ "name": "darktable-classic" }),
    )
    .unwrap();
    egui_pop_test::assert_keymap_clean(h.state().app());
    let app = h.state().app().handle().clone();
    let keys_of = |id: &str| app.keys_for(&egui_pop::model::ids::CommandId::new(id).unwrap());
    assert!(keys_of(COPY_COMMAND).contains(&"F7".to_string()));
    assert!(!keys_of(COPY_COMMAND).contains(&"F5".to_string()));
    assert!(keys_of(MOVE_COMMAND).contains(&"F8".to_string()));
    assert!(!keys_of(MOVE_COMMAND).contains(&"F6".to_string()));

    switch(&mut h, helios_gui::PANES);
    h.state()
        .library_mut()
        .set_albums(vec![helios_vault::collections::Album {
            kind: helios_vault::collections::ALBUM,
            id: "trip".into(),
            name: "Trip".into(),
            images: Vec::new(),
            rules: None,
            set: None,
            count: None,
        }]);
    h.state()
        .library_mut()
        .with_gallery(SECOND_PANE, |l| l.set_collection(Some("trip")));
    let b = cell_in(&h, "helios.vault", "b.jpg");
    click_at(&mut h, b);
    app.focus_panel(&PanelId::new("helios.vault").unwrap());
    h.run_steps(3);

    // F5 between two panes: darktable's purple label, no copy.
    h.key_press(egui::Key::F5);
    h.run_steps(4);
    assert!(
        h.state()
            .library()
            .entry("b")
            .unwrap()
            .labels
            .contains(&"purple".to_string()),
        "F5 put the purple label"
    );
    assert!(
        !h.state().history().iter().any(|r| r.id == COPY_COMMAND),
        "F5 did not copy"
    );

    // F7 copies to the other pane's album.
    h.key_press(egui::Key::F7);
    h.run_steps(4);
    let copy = h
        .state()
        .history()
        .into_iter()
        .rev()
        .find(|r| r.id == COPY_COMMAND)
        .expect("F7 ran the copy");
    let result = copy.result.unwrap();
    assert_eq!(result["done"], true, "{result}");
    assert_eq!(result["to"], json!({ "kind": "album", "id": "trip" }));
}

/// The rename dialog says what else the rename updates: the templates
/// and smart albums naming the branch, counted from the library's copies.
#[test]
fn the_keyword_rename_dialog_notes_what_else_it_updates() {
    let mut h = harness();
    {
        let mut lib = h.state().library_mut();
        let tagged: Vec<Entry> = entries()
            .into_iter()
            .map(|mut e| {
                e.tags = vec!["Animals|Dog".into()];
                e
            })
            .collect();
        lib.set_entries(tagged);
        lib.set_templates(vec![
            helios_gui::library::Template {
                name: "Pets".into(),
                keywords: vec!["Animals|Dog".into()],
                ..Default::default()
            },
            helios_gui::library::Template {
                name: "Sea".into(),
                keywords: vec!["sea".into()],
                ..Default::default()
            },
        ]);
        let rule = |value: &str| {
            helios_vault::rules::Rule::parse(&json!({ "match": "all", "rules": [
                { "field": "keyword", "op": "has", "value": value },
            ] }))
            .unwrap()
        };
        let smart = |id: &str, value: &str| helios_vault::collections::Album {
            kind: helios_vault::collections::SMART,
            id: id.into(),
            name: id.into(),
            images: Vec::new(),
            rules: Some(rule(value)),
            set: None,
            count: None,
        };
        lib.set_albums(vec![smart("dogs", "Animals"), smart("beach", "sea")]);
    }
    h.run_steps(3);
    answer(
        &mut h,
        "library.keyword.rename",
        json!({ "from": "Animals" }),
    )
    .unwrap();
    h.run_steps(3);
    h.get_by_label("Rename “Animals”");
    h.get_by_label("Also updates templates: 1, smart albums: 1");
    // Nothing else names it: no note.
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(h.query_by_label("Rename “Animals”").is_none(), "closed");
    answer(
        &mut h,
        "library.keyword.rename",
        json!({ "from": "Animals|Dog" }),
    )
    .unwrap();
    h.run_steps(3);
    h.get_by_label("Rename “Animals|Dog”");
    h.get_by_label("Also updates templates: 1");
}
