//! The Library's gallery component (`docs/design/library-search.md`,
//! section 6, slice G1): each host gives its options and the gallery
//! draws what they ask (no search field without search, no sources
//! without sources, no sort or view options when hidden); the main
//! window's panel and the Library window each draw a gallery of their
//! own, so filtering, restricting or selecting in one leaves the other
//! as it was, and commands act on the one with input; and the facets bar
//! lists the filter keys declared, a module's key included, a click
//! adding its term.
//!
//! Slice G2 (owner, 2026-11-17): a gallery is an explorer of two linked
//! parts, its Filters (no photos) and its Results (the photos as
//! thumbnails at a size or as a list); each view has its own
//! auto-advance, a toggle in its Results bar.
//!
//! #5265: a Details mode (columns sorted as the gallery, kept per view);
//! the list and the details open a photo on Enter or a double click and
//! carry photos out on a drag; a narrow bar keeps Compare on one line.
//!
//! #5345: the grid's thumbnails keep their size as the view widens, which
//! shows more columns, as catalogue apps do; the workspace keeps the size
//! the user zooms to, an older count per row turned into one as it shows.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use egui_pop::views::library::filter::Filter;
use helios_core::Message;
use helios_gui::library::DraggedPhotos;
use helios_gui::library::{
    EXPLORER, Entry, GalleryOptions, Library, MAIN_GALLERY, SearchKey, explorer_of,
};
use helios_template::{ResultsColumn, ResultsDesc, ResultsMode};

/// The Library window's home view's gallery, as the full Library
/// draws it.
const WINDOW_GALLERY: &str = GalleryOptions::HOME.id;

/// The Results bar's auto-advance toggle's name (and tooltip).
const AUTO_ADVANCE: &str =
    "Auto-advance: after a rating, flag or reject from the keyboard, go to the next photo";

fn library() -> Rc<RefCell<Library>> {
    let mut lib = Library::default();
    lib.set_entries(
        ["a", "b", "c"]
            .iter()
            .map(|id| Entry {
                id: (*id).into(),
                name: format!("{id}.jpg"),
                ..Entry::default()
            })
            .collect(),
    );
    Rc::new(RefCell::new(lib))
}

fn harness(lib: &Rc<RefCell<Library>>, options: GalleryOptions) -> Harness<'static> {
    let lib = lib.clone();
    // egui's default fonts lack the sort arrow (the shell installs
    // Helios's); these tests read labels, not pixels.
    let mut h = Harness::builder()
        .allow_missing_glyphs()
        .with_size(egui::vec2(480.0, 640.0))
        .build_ui(move |ui| lib.borrow_mut().show(ui, &options));
    h.run();
    h
}

/// The main gallery's Filters with its sources, as a host drawing the
/// whole view gives them (a test's look at both parts).
const MAIN_FILTERS: GalleryOptions = GalleryOptions {
    sources: helios_gui::library::SourcesPlace::Header,
    ..GalleryOptions::FILTERS_PANEL
};

/// Both parts of a gallery, each in a panel of its own as the workbench
/// places them: the Filters at the start, the Results in the rest.
fn whole(
    lib: &Rc<RefCell<Library>>,
    filters: GalleryOptions,
    results: GalleryOptions,
) -> Harness<'static> {
    let lib = lib.clone();
    let mut h = Harness::builder()
        .allow_missing_glyphs()
        .with_size(egui::vec2(720.0, 640.0))
        .build_ui(move |ui| {
            egui::Panel::left("filters")
                .exact_size(280.0)
                .show(ui, |ui| lib.borrow_mut().show(ui, &filters));
            egui::CentralPanel::default().show(ui, |ui| lib.borrow_mut().show(ui, &results));
        });
    h.run();
    h
}

/// The main gallery whole: its Filters and its Results.
fn main_whole(lib: &Rc<RefCell<Library>>) -> Harness<'static> {
    whole(lib, MAIN_FILTERS, GalleryOptions::RESULTS_PANEL)
}

/// The Library window's home view whole: its Filters instance and its
/// Results.
fn home_whole(lib: &Rc<RefCell<Library>>) -> Harness<'static> {
    whole(lib, GalleryOptions::HOME_FILTERS, GalleryOptions::HOME)
}

fn has(h: &Harness, label: &str) -> bool {
    h.query_by_label(label).is_some()
}

#[test]
fn the_options_choose_what_the_gallery_draws() {
    let lib = library();
    let main = main_whole(&lib);
    assert!(has(&main, "Search images"), "the main panel has its field");
    assert!(has(&main, AUTO_ADVANCE), "and its view options");
    assert!(has(&main, "3 of 3"), "and its count");
    assert!(has(&main, "Folders"), "and its sources");
    drop(main);

    let bare = harness(&lib, GalleryOptions::BARE);
    assert!(!has(&bare, "Search images"), "no search: no field");
    assert!(!has(&bare, AUTO_ADVANCE), "no view options");
    assert!(!has(&bare, "3 of 3"), "no sort and count");
    assert!(!has(&bare, "Folders"), "no sources");
    assert!(has(&bare, "Images"), "the grid stays");
    drop(bare);

    let only_search = GalleryOptions {
        view_options: false,
        sort_count: false,
        ..GalleryOptions::RESULTS_PANEL
    };
    let h = whole(&lib, MAIN_FILTERS, only_search);
    assert!(has(&h, "Search images"));
    assert!(!has(&h, AUTO_ADVANCE));
    assert!(!has(&h, "3 of 3"));
}

#[test]
fn the_filters_panel_holds_no_photos_and_the_results_panel_shows_them() {
    let lib = library();
    let filters = harness(&lib, GalleryOptions::FILTERS_PANEL);
    assert!(has(&filters, "Search images"), "the Filters search");
    assert!(
        !has(&filters, "Folders"),
        "the sources are the Explore panel's"
    );
    assert!(!has(&filters, "Images"), "no grid in the Filters");
    assert!(!has(&filters, "a.jpg"), "no photo in the Filters");
    assert!(!has(&filters, AUTO_ADVANCE), "no view options");
    drop(filters);

    let results = harness(&lib, GalleryOptions::RESULTS_PANEL);
    assert!(has(&results, "Images"), "the Results show the grid");
    assert!(has(&results, "a.jpg"), "and its photos");
    assert!(has(&results, "3 of 3"), "with the count");
    assert!(has(&results, "View as"), "how they show");
    assert!(has(&results, AUTO_ADVANCE), "and auto-advance");
    assert!(!has(&results, "Search images"), "no search in the Results");
    assert!(!has(&results, "Folders"), "no sources in the Results");
}

#[test]
fn the_filters_feed_the_results_of_their_explorer() {
    // Linked by the gallery both draw: what the Filters panel filters is
    // what its Results panel shows, the Library window's untouched.
    assert_eq!(GalleryOptions::FILTERS_PANEL.id, EXPLORER.gallery);
    assert_eq!(GalleryOptions::RESULTS_PANEL.id, EXPLORER.gallery);
    assert_eq!(explorer_of(EXPLORER.filters), Some(EXPLORER));
    assert_eq!(explorer_of(EXPLORER.results), Some(EXPLORER));
    assert_eq!(explorer_of("helios.viewport"), None);

    let lib = library();
    let mut filters = harness(&lib, GalleryOptions::FILTERS_PANEL);
    // Typed as a hand types: the field focused by a click, then a key.
    filters.get_by_label("Search images").click();
    filters.run();
    filters.event(egui::Event::Text("b".into()));
    filters.run();
    filters.run();
    drop(filters);
    let results = harness(&lib, GalleryOptions::RESULTS_PANEL);
    drop(results);
    let mut lib = lib.borrow_mut();
    assert_eq!(lib.gallery_id(), MAIN_GALLERY);
    assert!(
        !lib.filter().is_empty(),
        "the Results' gallery has the filter typed in its Filters"
    );
    lib.with_gallery(WINDOW_GALLERY, |lib| {
        assert!(lib.filter().is_empty(), "the window's stays as it was");
    });
}

#[test]
fn the_results_mode_and_size_are_each_view_s_and_kept() {
    let lib = library();
    let thumbs = |lib: &Library| lib.results();
    assert_eq!(thumbs(&lib.borrow()), ResultsDesc::default());
    {
        let mut lib = lib.borrow_mut();
        lib.set_results(&ResultsDesc {
            mode: ResultsMode::List,
            size: Some(192),
            ..ResultsDesc::default()
        });
        assert!(
            lib.take_results_changes().is_empty(),
            "set from the workspace"
        );
    }
    // Shown as a list: the photos are rows, the grid is gone.
    let results = harness(&lib, GalleryOptions::RESULTS_PANEL);
    assert!(has(&results, "a.jpg"), "a row per photo");
    drop(results);
    let mut lib = lib.borrow_mut();
    assert_eq!(
        lib.results(),
        ResultsDesc {
            mode: ResultsMode::List,
            size: Some(192),
            ..ResultsDesc::default()
        }
    );
    lib.with_gallery(WINDOW_GALLERY, |lib| {
        assert_eq!(lib.results(), ResultsDesc::default(), "the window's own");
    });
}

#[test]
fn the_view_menu_changes_the_results_and_asks_to_keep_them() {
    let lib = library();
    let mut results = harness(&lib, GalleryOptions::RESULTS_PANEL);
    results.get_by_label("View as").click();
    results.run();
    results.get_by_label("List").click();
    results.run();
    assert!(has(&results, "a.jpg"), "a row per photo");
    drop(results);
    let mut lib = lib.borrow_mut();
    assert_eq!(lib.results().mode, ResultsMode::List);
    assert_eq!(
        lib.take_results_changes(),
        [(MAIN_GALLERY.to_string(), lib.results())],
        "the host keeps it with the view"
    );
}

/// A Library of `n` photos, `p000.jpg` on.
fn library_of(n: usize) -> Rc<RefCell<Library>> {
    let mut lib = Library::default();
    lib.set_entries(
        (0..n)
            .map(|i| Entry {
                id: format!("p{i:03}"),
                name: format!("p{i:03}.jpg"),
                ..Entry::default()
            })
            .collect(),
    );
    Rc::new(RefCell::new(lib))
}

/// The grid's first row: how many cells it holds, and the first one's
/// width.
fn first_row(h: &Harness, n: usize) -> (usize, f32) {
    let cell = |i: usize| {
        h.query_all_by_label(&format!("p{i:03}.jpg"))
            .map(|c| c.rect())
            .next()
    };
    let first = cell(0).expect("the first cell");
    let row = (0..n)
        .filter_map(cell)
        .filter(|r| (r.top() - first.top()).abs() < 1.0)
        .count();
    (row, first.width())
}

#[test]
fn the_grid_keeps_its_thumbnails_size_and_adds_columns_as_the_view_widens() {
    const N: usize = 60;
    let lib = library_of(N);
    let mut h = harness(&lib, GalleryOptions::RESULTS_PANEL);
    h.run();
    let (narrow, small) = first_row(&h, N);
    let kept = lib.borrow().results();
    h.set_size(egui::vec2(960.0, 640.0));
    h.run();
    let (wide, big) = first_row(&h, N);
    assert!(narrow > 1, "a single column: {narrow}");
    assert!(
        wide > narrow,
        "the wider view shows more columns: {narrow} then {wide}"
    );
    // A cell takes at most one column's share of what is left of a row
    // on top of the size.
    assert!(
        (big - small).abs() <= small / narrow as f32 + 8.0,
        "the thumbnails keep their size: {small} then {big}"
    );
    // The zoom kept is the size, the same before and after.
    assert!(kept.size.is_some() && kept.per_row.is_none(), "{kept:?}");
    assert_eq!(lib.borrow().results(), kept, "a resize keeps the zoom");
}

#[test]
fn an_older_count_per_row_becomes_the_size_it_gave_without_an_edit() {
    const N: usize = 60;
    let lib = library_of(N);
    lib.borrow_mut().set_results(&ResultsDesc {
        per_row: Some(3),
        ..ResultsDesc::default()
    });
    assert!(lib.borrow_mut().take_results_changes().is_empty());
    let mut h = harness(&lib, GalleryOptions::RESULTS_PANEL);
    h.run();
    let (shown, _) = first_row(&h, N);
    assert_eq!(shown, 3, "the count kept, at the width it is read at");
    let results = lib.borrow().results();
    assert!(
        results.size.is_some() && results.per_row.is_none(),
        "turned into a size: {results:?}"
    );
    // The same thumbnails show: no zoom of the user's, nothing for the
    // host to keep (kept, it would be an undo step nobody made, #5357).
    assert!(
        lib.borrow_mut().take_results_changes().is_empty(),
        "the host not asked to keep it"
    );
    // From then on, a wider view shows more of them.
    h.set_size(egui::vec2(960.0, 640.0));
    h.run();
    assert!(first_row(&h, N).0 > 3, "more columns once wider");
}

#[test]
fn auto_advance_is_each_view_s_own() {
    // #5252 A: ticking it in one view leaves the other's as it was, and
    // a mark from the keyboard advances only where it is on.
    let lib = library();
    {
        let mut lib = lib.borrow_mut();
        lib.with_gallery(WINDOW_GALLERY, |lib| lib.set_auto_advance(true));
        assert!(!lib.auto_advance(), "the main view's is off");
    }
    let results = harness(&lib, GalleryOptions::RESULTS_PANEL);
    let toggled = |h: &Harness| h.get_by_label(AUTO_ADVANCE).accesskit_node().toggled();
    assert_eq!(
        toggled(&results),
        Some(egui::accesskit::Toggled::False),
        "the main Results bar says off"
    );
    drop(results);
    let window = harness(&lib, GalleryOptions::HOME);
    assert_eq!(
        toggled(&window),
        Some(egui::accesskit::Toggled::True),
        "the window's says on"
    );
    drop(window);
    let mut lib = lib.borrow_mut();
    lib.activate(MAIN_GALLERY);
    lib.select(0);
    lib.rate(3).unwrap();
    assert_eq!(lib.selected(), Some(0), "no advance in the main view");
    lib.with_gallery(WINDOW_GALLERY, |lib| {
        lib.select(0);
        lib.rate(2).unwrap();
        assert_eq!(lib.selected(), Some(1), "the window's advances");
    });
}

#[test]
fn each_host_keeps_its_own_filter_restriction_and_selection() {
    // Owner, 2026-11-15: the Library views' active filters are apart.
    let lib = library();
    {
        let mut lib = lib.borrow_mut();
        lib.with_gallery(WINDOW_GALLERY, |lib| {
            lib.apply_filter(Filter::parse("a"));
            lib.set_collection(Some("test"));
            lib.select_ids(&["b".to_string()]);
        });
        lib.select_ids(&["c".to_string()]);
    }
    let main = main_whole(&lib);
    assert!(has(&main, "3 of 3"), "the main panel shows every photo");
    assert!(
        !has(&main, "Album: test"),
        "and no restriction of the window's"
    );
    drop(main);
    let window = home_whole(&lib);
    assert!(has(&window, "Album: test"), "the window shows its own");
    drop(window);

    let mut lib = lib.borrow_mut();
    assert_eq!(
        lib.gallery_id(),
        MAIN_GALLERY,
        "commands act on the panel's"
    );
    assert!(lib.filter().text.is_empty());
    assert_eq!(lib.collection(), None);
    assert_eq!(lib.selection(), ["c".to_string()]);
    lib.with_gallery(WINDOW_GALLERY, |lib| {
        assert_eq!(lib.filter().text.split_whitespace().next(), Some("a"));
        assert_eq!(lib.collection().as_deref(), Some("test"));
        assert_eq!(lib.selection(), ["b".to_string()]);
    });
    // Lifting the panel's scope leaves the window's.
    lib.show_all();
    lib.with_gallery(WINDOW_GALLERY, |lib| {
        assert_eq!(lib.collection().as_deref(), Some("test"));
    });
}

#[test]
fn the_host_with_input_is_the_one_commands_act_on() {
    let lib = library();
    let mut window = harness(&lib, GalleryOptions::HOME);
    // A click in the window's grid: its gallery is the one in force.
    window.get_by_label("b.jpg").click();
    window.run();
    drop(window);
    let mut lib = lib.borrow_mut();
    assert_eq!(lib.focused_gallery(), WINDOW_GALLERY);
    assert_eq!(lib.gallery_id(), WINDOW_GALLERY);
    assert_eq!(lib.selection(), ["b".to_string()]);
    lib.with_gallery(MAIN_GALLERY, |lib| {
        assert!(lib.selection().is_empty(), "the panel's selection stays");
    });
}

#[test]
fn a_module_s_filter_key_shows_in_the_facets_bar() {
    let lib = library();
    {
        let mut lib = lib.borrow_mut();
        lib.search_keys_mut()
            .register(
                SearchKey::new("test-culling", "sharpness", Message::plain("Sharpness"))
                    .facet("sharpness")
                    .finite(&["high", "low"]),
            )
            .unwrap();
        lib.apply_filter(Filter::parse("rating>=1"));
        let mut counts = BTreeMap::new();
        counts.insert(
            "sharpness".to_string(),
            BTreeMap::from([("high".to_string(), 2u64)]),
        );
        lib.set_facets(helios_vault::Facets(counts));
    }
    let mut h = main_whole(&lib);
    assert!(has(&h, "Sharpness"), "the key's label heads its line");
    h.get_by_label("high 2").click();
    h.run();
    drop(h);
    let filter = lib.borrow().filter().clone();
    assert_eq!(filter.min_rating, Some(1), "the filter keeps its terms");
    assert!(
        filter.text.contains("sharpness:high"),
        "the click adds the module's term: {filter:?}"
    );
}

/// Whether a node is named `label` (a row's text is a node of its own
/// beside the row).
fn any(h: &Harness, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

/// Three photos with details.
fn detailed() -> Vec<Entry> {
    [("a", 3, 2_000_000), ("b", 5, 1_000), ("c", 1, 30_000_000)]
        .iter()
        .map(|&(id, rating, bytes)| Entry {
            id: id.into(),
            name: format!("{id}.jpg"),
            rating,
            bytes: Some(bytes),
            camera_make: Some("Fujifilm".into()),
            camera_model: Some("X-T5".into()),
            ..Entry::default()
        })
        .collect()
}

/// A library of [`detailed`] photos, shown as `mode`.
fn library_as(mode: ResultsMode) -> Rc<RefCell<Library>> {
    let lib = library();
    {
        let mut lib = lib.borrow_mut();
        lib.set_entries(detailed());
        lib.set_results(&ResultsDesc {
            mode,
            ..ResultsDesc::default()
        });
    }
    lib
}

/// The rect of the node named `label`: a row's (its button), when its
/// text is a node of its own too; the part in view (a details row is
/// as wide as its columns, wider than the view).
fn rect_of(h: &Harness, label: &str) -> egui::Rect {
    let nodes: Vec<_> = h.query_all_by_label(label).collect();
    let rect = nodes
        .iter()
        .find(|n| n.accesskit_node().role() == egui::accesskit::Role::Button)
        .or(nodes.first())
        .unwrap_or_else(|| panic!("no node named {label}"))
        .rect();
    rect.intersect(h.ctx.content_rect())
}

/// A click on the node named `label`, where it is in view.
fn click_on(h: &mut Harness, label: &str) {
    let at = rect_of(h, label).center();
    h.event(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
}

#[test]
fn details_show_the_columns_and_sort_as_the_gallery() {
    let lib = library_as(ResultsMode::Details);
    // Wide enough for every default column (the table draws the columns
    // in view only).
    let shown = lib.clone();
    let mut h = Harness::builder()
        .allow_missing_glyphs()
        .with_size(egui::vec2(1400.0, 640.0))
        .build_ui(move |ui| shown.borrow_mut().show(ui, &GalleryOptions::RESULTS_PANEL));
    h.run();
    // The default columns' headers, named for screen readers; the
    // gallery's sort (capture time, up) on its column.
    assert!(any(&h, "File name"));
    assert!(any(&h, "Rating"));
    assert!(any(&h, "File size"));
    assert!(any(&h, "Camera"));
    assert!(
        h.query_all_by_label_contains("Capture time")
            .any(|n| n.accesskit_node().role() == egui::accesskit::Role::Button),
        "the capture time's header"
    );
    assert!(any(&h, "a.jpg"), "a row per photo");
    assert!(any(&h, "2.0 MB"), "its size");
    assert!(any(&h, "Fujifilm X-T5"), "its camera");
    drop(h);

    // In the window: a click on the File name header (the first column, in
    // view in the narrow panel) sorts that pane alone by name (its own
    // sort, the library's left as it was), its header then says so.
    let mut shell = helios_gui::Shell::new(helios_gui::helios_panels(), None);
    shell.set_library(detailed());
    shell.library_mut().set_results(&ResultsDesc {
        mode: ResultsMode::Details,
        ..ResultsDesc::default()
    });
    let mut h = helios_gui::headless::harness(shell, egui::vec2(1600.0, 1000.0));
    h.run_steps(4);
    h.query_all_by_label("File name")
        .next()
        .expect("the File name header")
        .click();
    h.run_steps(4);
    assert_eq!(
        h.state().library().gallery_sort(),
        helios_vault::Order::asc(helios_vault::Sort::Name),
        "the header sorted its pane"
    );
    assert_eq!(
        h.state().library().sort(),
        helios_vault::Order::asc(helios_vault::Sort::Captured),
        "the library's sort is left as it was"
    );
    assert!(
        h.query_all_by_label("File name").next().is_none()
            && h.query_all_by_label_contains("File name").next().is_some(),
        "the File name header says it sorts"
    );
}

#[test]
fn the_details_columns_are_each_view_s_and_kept() {
    let lib = library_as(ResultsMode::Details);
    let columns = vec![
        ResultsColumn {
            id: "name".into(),
            width: Some(240),
        },
        ResultsColumn {
            id: "iso".into(),
            width: None,
        },
    ];
    lib.borrow_mut().set_results(&ResultsDesc {
        mode: ResultsMode::Details,
        columns: columns.clone(),
        ..ResultsDesc::default()
    });
    let h = harness(&lib, GalleryOptions::RESULTS_PANEL);
    assert!(any(&h, "ISO"), "the chosen column");
    assert!(!any(&h, "Camera"), "a column not chosen");
    drop(h);
    let mut lib = lib.borrow_mut();
    assert_eq!(lib.results().columns, columns);
    assert_eq!(lib.results().mode, ResultsMode::Details);
    lib.with_gallery(WINDOW_GALLERY, |lib| {
        assert_eq!(lib.results(), ResultsDesc::default(), "the window's own");
    });
}

/// Enter on the focused view, then a double click on a row, open a
/// photo, in the list and in the details.
#[test]
fn list_and_details_open_a_photo_on_enter_and_double_click() {
    for mode in [ResultsMode::List, ResultsMode::Details] {
        let lib = library_as(mode);
        // Frames a sixtieth of a second apart: kittest's default (a
        // quarter) puts a double click's two clicks past egui's delay.
        let shown = lib.clone();
        let mut h = Harness::builder()
            .allow_missing_glyphs()
            .with_step_dt(1.0 / 60.0)
            .with_size(egui::vec2(480.0, 640.0))
            .build_ui(move |ui| shown.borrow_mut().show(ui, &GalleryOptions::RESULTS_PANEL));
        h.run();
        click_on(&mut h, "b.jpg");
        h.run();
        h.key_press(egui::Key::Enter);
        h.run();
        assert_eq!(
            lib.borrow_mut().take_activated().as_deref(),
            Some("b"),
            "{mode:?}: Enter opens the cursor's photo"
        );
        let at = rect_of(&h, "c.jpg").center();
        h.event(egui::Event::PointerMoved(at));
        for _ in 0..2 {
            h.event(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            });
            h.event(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            });
        }
        h.run();
        assert_eq!(
            lib.borrow_mut().take_activated().as_deref(),
            Some("c"),
            "{mode:?}: a double click opens the row's photo"
        );
    }
}

/// A drag from a row carries the photos out, as from a thumbnail: the
/// selection when the row is in it. A thumbnail's too, once the press
/// is decidedly a drag.
#[test]
fn a_drag_from_a_row_carries_the_photos_out() {
    for mode in [
        ResultsMode::List,
        ResultsMode::Details,
        ResultsMode::Thumbnails,
    ] {
        let lib = library_as(mode);
        lib.borrow_mut()
            .select_ids(&["a".to_string(), "b".to_string()]);
        let mut h = harness(&lib, GalleryOptions::RESULTS_PANEL);
        let from = rect_of(&h, "a.jpg").center();
        h.event(egui::Event::PointerMoved(from));
        h.event(egui::Event::PointerButton {
            pos: from,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        h.run();
        for step in 1..=4 {
            h.event(egui::Event::PointerMoved(
                from + egui::vec2(0.0, 20.0 * step as f32),
            ));
            h.run();
        }
        let carried =
            egui_pop::api::bus::drag::payload::<DraggedPhotos>(&h.ctx).map(|p| p.0.clone());
        assert_eq!(
            carried,
            Some(vec!["a".to_string(), "b".to_string()]),
            "{mode:?}: the selection goes"
        );
        h.event(egui::Event::PointerButton {
            pos: from,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        });
        h.run();
    }
}

/// In a narrow panel the Results bar keeps Compare on one line: its icon
/// alone, named, beside the view menu.
#[test]
fn a_narrow_bar_keeps_compare_on_one_line() {
    let lib = library();
    lib.borrow_mut()
        .select_ids(&["a".to_string(), "b".to_string()]);
    let lib2 = lib.clone();
    let options = GalleryOptions::RESULTS_PANEL;
    let mut h = Harness::builder()
        .allow_missing_glyphs()
        .with_size(egui::vec2(230.0, 400.0))
        .build_ui(move |ui| lib2.borrow_mut().show(ui, &options));
    h.run();
    let compare = rect_of(&h, "Compare");
    let line = rect_of(&h, "View as").height();
    assert!(
        compare.height() <= line + 1.0,
        "Compare on one line: {compare:?}, a line {line}"
    );
    drop(h);
    // Wide, its words.
    let h = harness(&lib, GalleryOptions::RESULTS_PANEL);
    assert!(rect_of(&h, "Compare").width() > rect_of(&h, "Compare").height() * 1.5);
}

/// A press on a cell, the pointer moved by `wobble` (a few pixels, as a
/// mouse or a touchpad moves during a click) over several frames, then
/// let go there.
fn wobbly_click(h: &mut Harness, label: &str, wobble: egui::Vec2) {
    let at = rect_of(h, label).center();
    h.event(egui::Event::PointerMoved(at));
    h.event(egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.run();
    for step in 1..=4 {
        h.event(egui::Event::PointerMoved(at + wobble * (step as f32 / 4.0)));
        h.run();
    }
    h.event(egui::Event::PointerButton {
        pos: at + wobble,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run();
}

/// A click whose pointer moves a few pixels between the press and the
/// release selects the cell clicked, in the grid and the list alike: no
/// photo drag starts below the drag threshold (a drag refused on every
/// click was the owner's log of clicks that never selected).
#[test]
fn a_click_that_moves_a_few_pixels_selects_the_cell() {
    for mode in [ResultsMode::Thumbnails, ResultsMode::List] {
        for wobble in [egui::vec2(3.0, 2.0), egui::vec2(-4.0, 4.0)] {
            let lib = library_as(mode);
            lib.borrow_mut().select_ids(&["a".to_string()]);
            // Frames a sixtieth of a second apart: the click lasts a
            // few frames, as a user's (kittest's default quarter would
            // hold it past egui's click time).
            let shown = lib.clone();
            let mut h = Harness::builder()
                .allow_missing_glyphs()
                .with_step_dt(1.0 / 60.0)
                .with_size(egui::vec2(480.0, 640.0))
                .build_ui(move |ui| shown.borrow_mut().show(ui, &GalleryOptions::RESULTS_PANEL));
            h.run();
            wobbly_click(&mut h, "c.jpg", wobble);
            let carried = egui_pop::api::bus::drag::payload::<DraggedPhotos>(&h.ctx).is_some()
                || egui_pop::api::bus::drag::ended::<DraggedPhotos>(&h.ctx).is_some();
            drop(h);
            assert_eq!(
                lib.borrow().selection(),
                ["c".to_string()],
                "{mode:?}, moved {wobble:?}: the click selects the cell"
            );
            assert!(!carried, "{mode:?}, moved {wobble:?}: no photo drag");
        }
    }
}

/// A folder on another node, as a new selection of the Library names it.
const NODE_FOLDER: &str = "helios-node:0123456789abcdef/photos/2024";

/// A Library of `n` photos, `p000.jpg` on.
fn many(n: usize) -> Rc<RefCell<Library>> {
    let mut lib = Library::default();
    lib.set_entries(
        (0..n)
            .map(|i| Entry {
                id: format!("p{i:03}"),
                name: format!("p{i:03}.jpg"),
                ..Entry::default()
            })
            .collect(),
    );
    Rc::new(RefCell::new(lib))
}

/// The ids `range` of [`many`]'s photos.
fn ids(range: std::ops::Range<usize>) -> Vec<String> {
    range.map(|i| format!("p{i:03}")).collect()
}

/// The node folder chosen in the gallery in force: its fresh query
/// asked (its fill said), the grid emptied until it answers. The query.
fn choose_node_folder(lib: &Rc<RefCell<Library>>) -> u64 {
    let mut lib = lib.borrow_mut();
    lib.set_folder(Some(NODE_FOLDER));
    let main = lib.focused_gallery().to_string();
    let asked = lib.take_queries();
    let asked = asked
        .iter()
        .find(|a| a.gallery == main)
        .expect("the folder's query");
    assert!(asked.fresh, "a new selection");
    lib.fill_asked(&main, asked.id, true);
    asked.id
}

/// The query `query`'s progress: `expected` counted, the ids `came`
/// come since the last, `received` in all. Whether it was kept.
fn progress_of(
    lib: &Rc<RefCell<Library>>,
    query: u64,
    expected: usize,
    received: usize,
    came: &[String],
) -> bool {
    let mut lib = lib.borrow_mut();
    let main = lib.focused_gallery().to_string();
    lib.set_progress(&main, query, Some(expected), received, came)
}

/// A grid harness with frames a sixtieth of a second apart.
fn grid_harness(lib: &Rc<RefCell<Library>>) -> Harness<'static> {
    let shown = lib.clone();
    let mut h = Harness::builder()
        .allow_missing_glyphs()
        .with_step_dt(1.0 / 60.0)
        .with_size(egui::vec2(480.0, 640.0))
        .build_ui(move |ui| shown.borrow_mut().show(ui, &GalleryOptions::RESULTS_PANEL));
    h.run();
    h
}

/// Scrolls the grid to its end.
fn scroll_to_end(h: &mut Harness) {
    h.hover_at(egui::pos2(240.0, 400.0));
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, -10_000.0),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
    });
    // The scroll animates over a few passes.
    h.run_steps(60);
}

fn loading(number: usize, total: usize) -> String {
    format!("Loading image {number} of {total}")
}

/// A node folder counted at 290 photos, 20 of them come: the grid lays
/// out all 290 at once (its content as tall as 290 photos'), the 20 in
/// its first cells and pending cells for the rest, which Ctrl+A leaves
/// out.
#[test]
fn a_counted_selection_lays_out_its_pending_cells() {
    // 290 photos shown: the height the grid takes once answered.
    let full = many(290);
    let mut whole = grid_harness(&full);
    scroll_to_end(&mut whole);
    let last_real = rect_of(&whole, "p289.jpg");
    drop(whole);

    let lib = many(290);
    let query = choose_node_folder(&lib);
    assert!(progress_of(&lib, query, 290, 20, &ids(0..20)));
    assert_eq!(lib.borrow().shown(), ids(0..20), "the 20 come, in order");
    assert_eq!(lib.borrow().pending_len(), 290);
    let mut h = grid_harness(&lib);
    assert!(has(&h, &loading(21, 290)), "a pending cell after the 20");
    assert!(!has(&h, &loading(20, 290)), "the 20th cell is a photo");
    scroll_to_end(&mut h);
    assert_eq!(
        rect_of(&h, &loading(290, 290)),
        last_real,
        "as tall as 290 photos, scrolled to the same end"
    );
    drop(h);

    // Ctrl+A selects the photos come, never a pending cell.
    let mut h = grid_harness(&lib);
    wobbly_click(&mut h, "p000.jpg", egui::Vec2::ZERO);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run();
    drop(h);
    assert_eq!(lib.borrow().selection(), ids(0..20));
}

/// Each window of ids come takes the next pending cells in order; an
/// older query's progress sets nothing; the answer leaves no pending
/// cell.
#[test]
fn rows_fill_the_pending_cells_until_the_answer_leaves_none() {
    let lib = many(30);
    let older = choose_node_folder(&lib);
    lib.borrow_mut().set_folder(None);
    let query = choose_node_folder(&lib);
    assert_ne!(older, query);
    let mut h = grid_harness(&lib);
    // Counted, none come yet: every cell pending.
    assert!(progress_of(&lib, query, 30, 0, &[]));
    h.run();
    assert!(has(&h, &loading(1, 30)), "the first cell pending");
    assert!(lib.borrow().shown().is_empty());
    for (from, to) in [(0, 4), (4, 7), (7, 12)] {
        assert!(progress_of(&lib, query, 30, to, &ids(from..to)));
        h.run();
        assert_eq!(lib.borrow().shown(), ids(0..to), "{to} come, in order");
        assert!(
            has(&h, &format!("p{:03}.jpg", to - 1)),
            "{to}: the last come shown"
        );
        assert!(
            !has(&h, &loading(to, 30)),
            "{to}: its cell is no longer pending"
        );
        assert!(has(&h, &loading(to + 1, 30)), "{to}: the next one is");
    }
    // The older query's progress, come late: neither its count nor its
    // ids.
    assert!(!progress_of(&lib, older, 500, 30, &ids(12..30)));
    h.run();
    assert_eq!(lib.borrow().pending_len(), 30);
    assert_eq!(lib.borrow().shown(), ids(0..12));
    assert!(!has(&h, &loading(13, 500)));
    // The answer: every photo, no pending cell.
    let main = lib.borrow().focused_gallery().to_string();
    assert!(
        lib.borrow_mut()
            .set_answer(&main, query, helios_vault::Facets::default(), ids(0..30))
    );
    h.run();
    assert_eq!(lib.borrow().pending_len(), 0);
    assert_eq!(lib.borrow().shown(), ids(0..30));
    assert!(
        h.query_all_by_label_contains("Loading image")
            .next()
            .is_none(),
        "no pending cell once answered"
    );
}

/// The Filters' search field takes its column's width, less its +, ×
/// and the Advanced button beside it: widening the column widens it.
#[test]
fn the_search_field_widens_with_its_column() {
    let field_width = |width: f32| {
        let lib = library();
        let lib2 = lib.clone();
        let mut h = Harness::builder()
            .allow_missing_glyphs()
            .with_size(egui::vec2(width, 1200.0))
            .build_ui(move |ui| lib2.borrow_mut().show(ui, &GalleryOptions::FILTERS_PANEL));
        h.run();
        let field = h.get_by_label("Search images").rect();
        let advanced = h.get_by_label("Advanced").rect();
        assert!(
            advanced.min.y < field.max.y,
            "Advanced on the field's line at {width}"
        );
        assert!(
            advanced.max.x <= width,
            "nothing past the column at {width}"
        );
        field.width()
    };
    let narrow = field_width(640.0);
    let wide = field_width(960.0);
    assert!(
        wide - narrow >= 300.0,
        "the field widens with its column: {narrow} then {wide}"
    );
}
