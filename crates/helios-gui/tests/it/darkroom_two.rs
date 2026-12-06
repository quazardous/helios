//! Two Darkroom topologies on two photos (`helios_gui::darkrooms`): the
//! main window's and one opened by `darkroom.open_in_new_window` in a
//! window of its own. One edits at a time, the store holding its photo's
//! values; giving the turn to the other opens its photo again, each
//! photo keeping its own undo. An edit and an undo in one leave the
//! other's untouched; an undo asked from the one not editing gives it the
//! turn instead of walking the other photo; closing the window leaves the
//! main window's Darkroom working.

use egui_kittest::Harness;
use egui_pop::api::windows::WindowId;
use egui_pop::model::commands::Origin as PopOrigin;
use helios_gui::Shell;
use helios_gui::contexts::{self, Opened};
use helios_gui::darkrooms;
use helios_gui::dialogs::{Request, request_from};
use helios_gui::persist::Persist;
use helios_shell::commands::Origin;
use helios_values::HistoryScope;
use helios_vault_sqlite::SqliteStore;
use serde_json::{Value, json};

use crate::view_undo::{EV, follow, set, steps, value};

/// The host's part: the photo a Darkroom that took the turn edits,
/// opened again; which it was.
fn host_opens(h: &mut Harness<'static, Shell>, persist: &mut Persist<SqliteStore>) -> String {
    let photo = h
        .state_mut()
        .take_darkroom_open()
        .expect("a Darkroom took the turn: its photo to open");
    let id = helios_vault::ImageId::from_hex(&photo).unwrap();
    crate::view_undo::open(h, persist, id);
    photo
}

fn state(h: &Harness<'static, Shell>) -> Value {
    h.state().darkrooms_state()
}

/// Edit › Undo asked from the window `window` drew.
fn undo_from(h: &mut Harness<'static, Shell>, window: &str) {
    let app = h.state().app().handle().clone();
    let viewport = if window == "main" {
        egui::ViewportId::ROOT
    } else {
        app.window_viewport(&WindowId::new(window))
            .expect("the window is open")
    };
    let ctx = h.ctx.clone();
    request_from(
        &ctx,
        viewport,
        Request::Run("edit.undo".into(), Value::Null, Origin::User),
    );
    follow(h);
}

#[test]
fn two_darkrooms_on_two_photos_keep_their_own_edit_and_undo() {
    let root = crate::view_undo::temp("darkroom-two");
    let (mut h, mut persist) = crate::view_undo::window(&root);
    let a = state(&h)["photos"]["main"]
        .as_str()
        .expect("the main window's Darkroom edits the photo opened")
        .to_string();
    // The main window in the Darkroom place, as the user sees it.
    contexts::open(
        h.state().app().handle(),
        &Opened::File(root.join("photos").join("a.png")),
        &PopOrigin::User,
    );
    follow(&mut h);
    let a0 = value(&h, EV).unwrap();
    set(&h, EV, a0 + 1.0, None);
    follow(&mut h);
    assert_eq!(steps(&h, HistoryScope::Image), 1, "photo A's edit");

    // A second photo, edited in a Darkroom in a new window.
    let file = root.join("photos").join("b.png");
    image::RgbImage::from_fn(10, 6, |x, _| image::Rgb([(x * 25) as u8, 40, 200]))
        .save(&file)
        .unwrap();
    let b = persist.vault().import_file(&file, 2).unwrap().hex();
    h.state_mut()
        .run(
            darkrooms::OPEN_IN_NEW_WINDOW,
            json!({ "photo": b }),
            Origin::User,
        )
        .unwrap();
    follow(&mut h);
    assert_eq!(host_opens(&mut h, &mut persist), b);
    let s = state(&h);
    assert_eq!(s["active"], darkrooms::WINDOW, "{s}");
    assert_eq!(s["photos"]["main"], a.as_str());
    assert_eq!(s["photos"][darkrooms::WINDOW], b.as_str());
    // Its topology: a second Darkroom, homed in its window, its image
    // its core.
    let topologies = h.state().studio_topologies();
    let homes: Vec<&str> = topologies["topologies"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["template"] == "darkroom")
        .map(|n| n["home"].as_str().unwrap())
        .collect();
    assert!(
        homes.contains(&darkrooms::WINDOW) && homes.contains(&"main"),
        "two Darkroom topologies: {topologies}"
    );

    // An edit and its undo in B.
    let b0 = value(&h, EV).unwrap();
    assert_eq!(steps(&h, HistoryScope::Image), 0, "B's own undo, empty");
    set(&h, EV, b0 + 2.0, None);
    follow(&mut h);
    undo_from(&mut h, darkrooms::WINDOW);
    assert_eq!(value(&h, EV), Some(b0), "B's edit undone");

    // An undo asked from the main window's Darkroom (its Modules
    // focused), which is not editing: it takes the turn, B's values
    // untouched.
    crate::view_undo::focus(&mut h, "helios.modules");
    undo_from(&mut h, "main");
    assert_eq!(state(&h)["active"], "main");
    assert_eq!(host_opens(&mut h, &mut persist), a);
    // A as it was left: its edit, and its undo.
    assert_eq!(value(&h, EV), Some(a0 + 1.0), "A's edit kept");
    assert_eq!(steps(&h, HistoryScope::Image), 1, "A's undo kept");
    undo_from(&mut h, "main");
    assert_eq!(value(&h, EV), Some(a0), "A's edit undone");

    // Closing the window ends its Darkroom; the main window's works on.
    h.state_mut().close_darkroom_window();
    follow(&mut h);
    let s = state(&h);
    assert_eq!(s["active"], "main");
    assert!(s["photos"].get(darkrooms::WINDOW).is_none(), "{s}");
    assert!(h.state_mut().take_darkroom_open().is_none());
    set(&h, EV, a0 + 0.5, None);
    follow(&mut h);
    undo_from(&mut h, "main");
    assert_eq!(value(&h, EV), Some(a0), "the main Darkroom still edits");
    let _ = std::fs::remove_dir_all(&root);
}
