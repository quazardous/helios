//! The Calibration focus on a synthetic chart picture: opened by its
//! command as a studio topology of its template's panels (the chart shot
//! its core, the measurements and the profiles), its corner handles dragged on the picture re-solve the chart,
//! the report shows, "Save the profile" keeps a profile through the node
//! (heard on its bus as the person's, one undoable step of the library's
//! history), the profile list's actions work, and with real viewports the
//! focus opens in an OS window of its own.

use egui::{Event, Modifiers, PointerButton, Pos2, ViewportId, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use egui_pop::api::windows::WindowId;
use helios_calibrate::lab::lab_to_xyz;
use helios_calibrate::{Layout, XRITE_CC24_2014 as CHART, working_to_xyz};
use helios_gui::shell::{CALIBRATE_COMMAND, CALIBRATE_WINDOW};
use helios_gui::{Shell, calibrate, headless, helios_panels};
use helios_photo::color::{apply, inverse};
use helios_shell::commands::Origin;
use helios_vault::{MemoryStore, Vault};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;

/// Where the chart's corner patches are in the picture.
const CORNERS: [[f64; 2]; 4] = [[60.0, 52.0], [340.0, 40.0], [348.0, 216.0], [48.0, 208.0]];
const SIZE: (usize, usize) = (400, 260);

/// A chart picture written as a TIFF in a folder of its own.
fn chart_picture(name: &str) -> (PathBuf, PathBuf) {
    chart_picture_in(std::env::temp_dir().join(format!("helios-{name}-{}", std::process::id())))
}

/// [`chart_picture`] in folder `dir`.
fn chart_picture_in(dir: PathBuf) -> (PathBuf, PathBuf) {
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let from_xyz = inverse(&working_to_xyz()).unwrap();
    let values: Vec<[f64; 3]> = CHART
        .patches
        .iter()
        .map(|p| apply(&from_xyz, lab_to_xyz(p.lab)).map(|v| 0.7 * v))
        .collect();
    let (w, h) = SIZE;
    let data = Layout::new(&CHART, CORNERS)
        .unwrap()
        .draw(w, h, &values, 0.01);
    let image = helios_core::Image::new(helios_core::Region::sized(w as u32, h as u32), 3, data);
    let picture = dir.join("chart.tif");
    std::fs::write(
        &picture,
        helios_export::encode(&image, &helios_export::Format::Tiff).unwrap(),
    )
    .unwrap();
    (dir, picture)
}

struct Setup {
    vault: Arc<Vault<MemoryStore>>,
    bus: Arc<helios_core::Bus>,
    history: helios_gui::library_history::LibraryHistory,
}

/// The node's service behind a writer another one may hold: each call
/// waits for `writer`, as a call waits for a vault another writer holds.
/// A call made on the frame's thread fails at once instead (`frame`: the
/// thread that runs the frames, once a test sets it): there it would wait
/// on the vault, and on the frame's own writer, deadlocked.
struct Held {
    service: Arc<dyn helios_inspect::rpc::Service>,
    writer: Arc<std::sync::Mutex<()>>,
    probe: Arc<Probe>,
}

/// What [`Held`] saw: the frame's thread, the calls that waited for the
/// writer off it, and those made on it.
#[derive(Default)]
struct Probe {
    frame: std::sync::OnceLock<std::thread::ThreadId>,
    waited: std::sync::atomic::AtomicUsize,
    on_frame: std::sync::atomic::AtomicUsize,
}

impl helios_inspect::rpc::Service for Held {
    fn call(
        &self,
        method: &str,
        params: Value,
        call: &helios_inspect::rpc::Call,
    ) -> Result<Value, helios_inspect::rpc::Error> {
        use std::sync::atomic::Ordering::SeqCst;
        if self.probe.frame.get() == Some(&std::thread::current().id()) {
            self.probe.on_frame.fetch_add(1, SeqCst);
            panic!("`{method}` asked the vault on the frame's thread");
        }
        let _writer = self.writer.try_lock().unwrap_or_else(|_| {
            self.probe.waited.fetch_add(1, SeqCst);
            self.writer.lock().unwrap()
        });
        self.service.call(method, params, call)
    }
}

/// A shell with the calibration commands run by a node over `vault`, as
/// the desktop wires them.
fn shell() -> (Shell, Setup) {
    shell_held(Arc::default(), Arc::default())
}

/// [`shell`], its node's calls waiting for `held`, seen by `probe`.
fn shell_held(held: Arc<std::sync::Mutex<()>>, probe: Arc<Probe>) -> (Shell, Setup) {
    let vault = Arc::new(Vault::new(MemoryStore::default()));
    let bus = Arc::new(helios_core::Bus::new());
    let mut shell = Shell::new(helios_panels(), None);
    let history = shell.library_history();
    {
        let vault = vault.clone();
        history.set_apply(Arc::new(move |changes, forward| {
            if forward {
                vault.replay(changes)
            } else {
                vault.revert(changes)
            }
        }));
    }
    calibrate::register(
        &mut shell,
        Some(Arc::new(
            helios_inspect::client::Client::in_process(Arc::new(Held {
                service: Arc::new(crate::node_layer::with_layer(
                    helios_node_core::endpoint::VaultService::new(
                        vault.clone(),
                        bus.clone(),
                        helios_core::jobs::Jobs::new(bus.clone()),
                        "test",
                    ),
                    &vault,
                    &bus,
                )),
                writer: held,
                probe,
            }))
            .with_origin("user"),
        )),
        history.clone(),
    )
    .unwrap();
    (
        shell,
        Setup {
            vault,
            bus,
            history,
        },
    )
}

/// A text field by its name (its label is drawn beside it too).
fn field(name: &str) -> egui_kittest::kittest::By<'_> {
    egui_kittest::kittest::By::new()
        .role(egui::accesskit::Role::TextInput)
        .label(name)
}

fn state(h: &Harness<'_, Shell>) -> Value {
    h.state().calibration_state()
}

/// Frames until what the focus asked of the node has landed: within a
/// minute (a deadline, not a count of frames). While busy it steps one
/// frame at a time: an answer landing asks for repaints, which a `run`
/// counts against its few steps.
fn settle(h: &mut Harness<'_, Shell>) {
    let end = std::time::Instant::now() + std::time::Duration::from_mins(1);
    h.run_steps(2);
    while state(h)["busy"] == true {
        assert!(std::time::Instant::now() < end, "still busy: {}", state(h));
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.step();
    }
    h.run();
}

/// A drag of the pointer from `from` to `to`, in steps.
fn drag(h: &mut Harness<'_, Shell>, from: Pos2, to: Pos2) {
    let button = |pressed| Event::PointerButton {
        pos: from,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.input_mut().events.push(Event::PointerMoved(from));
    h.run();
    h.input_mut().events.push(button(true));
    h.run();
    for k in 1..=6_u8 {
        let t = f32::from(k) / 6.0;
        h.input_mut()
            .events
            .push(Event::PointerMoved(from + (to - from) * t));
        h.run();
    }
    h.input_mut().events.push(Event::PointerButton {
        pos: to,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.run();
    h.run_steps(2);
}

#[test]
fn the_calibration_focus_solves_saves_and_lists_profiles() {
    let (dir, picture) = chart_picture("calibrate-focus");
    let (shell, setup) = shell();
    let heard = setup.bus.subscribe();
    let mut h = headless::harness(shell, vec2(1400.0, 900.0));
    h.run();

    // Opened on the shot, the handles on a centred rectangle; the dry run
    // answers through the node.
    h.state_mut()
        .run(CALIBRATE_COMMAND, json!({ "path": picture }), Origin::User)
        .unwrap();
    settle(&mut h);
    let s = state(&h);
    assert_eq!(s["open"], true);
    assert_eq!(s["corners"][0], json!([80.0, 52.0]), "{s}");
    let first = s["report"]["after"]["mean"].as_f64().expect("a report");
    assert!(first > 1.0, "corners off the patches: {first}");

    // Each handle dragged onto its patch's centre: the solve follows.
    for (i, target) in CORNERS.iter().enumerate() {
        let name = format!("Chart corner {}", i + 1);
        let from = h.get_by_label(&name).rect().center();
        let at = state(&h)["corners"][i].clone();
        let (x, y) = (at[0].as_f64().unwrap(), at[1].as_f64().unwrap());
        // Points per image pixel, from two handles' places.
        let (a, b) = (
            h.get_by_label("Chart corner 1").rect().center(),
            h.get_by_label("Chart corner 2").rect().center(),
        );
        let c = state(&h)["corners"].clone();
        let scale = f64::from(b.x - a.x) / (c[1][0].as_f64().unwrap() - c[0][0].as_f64().unwrap());
        let to = from
            + vec2(
                ((target[0] - x) * scale) as f32,
                ((target[1] - y) * scale) as f32,
            );
        drag(&mut h, from, to);
        // Its dry run lands before the next drag (an answer landing in a
        // drag's frames would count against their few steps).
        settle(&mut h);
        let c = &state(&h)["corners"][i];
        assert!(
            (c[0].as_f64().unwrap() - target[0]).abs() < 2.0
                && (c[1].as_f64().unwrap() - target[1]).abs() < 2.0,
            "corner {i}: {c} for {target:?}"
        );
    }
    // The last drag's dry run lands off the frame.
    settle(&mut h);
    let s = state(&h);
    let after = s["report"]["after"]["mean"].as_f64().expect("a report");
    assert!(after < 1.0, "on the patches: Delta E {after}, was {first}");
    assert_eq!(s["report"]["patches"].as_array().unwrap().len(), 24);
    // The report shows in the window.
    assert!(
        h.query_all_by_label_contains("Delta E after: mean")
            .next()
            .is_some()
    );

    // Named and saved by the person: through the node, heard as theirs,
    // one step of the library's history; listed at once.
    h.query(field("Profile name")).unwrap().focus();
    h.run();
    h.query(field("Profile name")).unwrap().type_text("Studio");
    h.run();
    h.get_by_label("Save the profile").click();
    settle(&mut h);
    let profiles = setup.vault.calibration_profiles().unwrap();
    assert_eq!(profiles.len(), 1, "{}", state(&h));
    let (id, doc) = &profiles[0];
    assert_eq!(doc["name"], "Studio");
    let ran: Vec<(String, String)> = heard
        .try_iter()
        .filter(|e| e.kind == "helios.control.command")
        .map(|e| {
            (
                e.payload["id"].as_str().unwrap().to_string(),
                e.payload["origin"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert!(
        ran.contains(&("calibrate.chart".to_string(), "user".to_string())),
        "{ran:?}"
    );
    assert_eq!(setup.history.line().undo.len(), 1);
    assert_eq!(
        setup.history.line().undo[0].label.text,
        "Save the calibration profile “Studio”"
    );
    assert_eq!(state(&h)["profiles"][0]["id"], id.as_str());

    // The list's actions: the camera's default, an export, a delete.
    h.get_by_label("Set as default: Studio").click();
    settle(&mut h);
    let camera = doc["camera"]["key"].as_str().unwrap().to_string();
    assert_eq!(state(&h)["defaults"][&camera], json!([id]), "{}", state(&h));
    h.get_by_label("Export: Studio").click();
    settle(&mut h);
    let exported: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".helios-chartprofile.json"))
        .collect();
    assert_eq!(exported.len(), 1, "{exported:?}");
    h.get_by_label("Delete: Studio").click();
    settle(&mut h);
    assert!(setup.vault.calibration_profiles().unwrap().is_empty());
    assert_eq!(state(&h)["profiles"], json!([]));
    let undo = setup.history.line().undo;
    assert_eq!(
        undo.last().unwrap().label.text,
        "Delete the calibration profile “Studio”"
    );

    // Imported back from its file.
    h.query(field("Profile file to import")).unwrap().focus();
    h.run();
    h.query(field("Profile file to import"))
        .unwrap()
        .type_text(&dir.join(&exported[0]).display().to_string());
    h.run();
    h.get_by_label("Import the profile").click();
    settle(&mut h);
    assert_eq!(setup.vault.calibration_profiles().unwrap().len(), 1);
    assert_eq!(state(&h)["profiles"][0]["name"], "Studio");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The Calibration opens as its topology: the template's panels in its
/// home window, the chart shot its core, said on the bus; its core shows
/// the shot and its handles, its inspectors the report and the profile
/// to make.
#[test]
fn the_calibration_opens_as_its_topology_with_the_templates_panels() {
    let (dir, picture) = chart_picture("calibrate-topology");
    let (shell, _setup) = shell();
    let mut h = headless::harness(shell, vec2(1400.0, 900.0));
    h.run();
    h.state_mut()
        .run(
            CALIBRATE_COMMAND,
            json!({ "path": picture, "corners": CORNERS }),
            Origin::User,
        )
        .unwrap();
    let calibration = |h: &Harness<'_, Shell>| {
        h.state().studio_topologies()["topologies"]
            .as_array()
            .and_then(|t| t.iter().find(|t| t["template"] == "calibration").cloned())
    };
    let end = std::time::Instant::now() + std::time::Duration::from_mins(1);
    let laid = |h: &Harness<'_, Shell>| {
        calibration(h).is_some_and(|t| t["panels"].as_array().is_some_and(|p| p.len() == 3))
    };
    while !laid(&h) {
        assert!(
            std::time::Instant::now() < end,
            "no Calibration topology: {}",
            h.state().studio_topologies()
        );
        h.step();
    }
    settle(&mut h);
    let t = calibration(&h).unwrap();
    assert_eq!(t["id"], "calibration#1");
    assert_eq!(t["home"], CALIBRATE_WINDOW);
    assert_eq!(t["core"], "helios.calibrate.shot");
    assert_eq!(
        t["panels"],
        json!([
            { "panel": "helios.calibrate.shot", "window": CALIBRATE_WINDOW, "role": "display" },
            { "panel": "helios.calibrate.report", "window": CALIBRATE_WINDOW, "role": "inspector" },
            { "panel": "helios.calibrate.profiles", "window": CALIBRATE_WINDOW, "role": "inspector" },
        ])
    );
    // The core shows the shot: its path, and its four handles on it.
    assert!(h.query(field("Chart shot")).is_some());
    for i in 1..=4 {
        assert!(h.query_by_label(&format!("Chart corner {i}")).is_some());
    }
    // Each panel has its tab; the inspectors show the report and the
    // profile to make.
    for title in ["Measurements", "Colour profiles"] {
        assert!(h.query_all_by_label(title).count() > 0, "{title}'s tab");
    }
    assert!(
        h.query_all_by_label_contains("Delta E after: mean")
            .next()
            .is_some()
    );
    assert!(h.query(field("Profile name")).is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The windows the main window's last pass declared, as eframe would
/// open them.
fn declared(h: &Harness<'static, Shell>) -> Vec<ViewportId> {
    h.output()
        .viewport_output
        .iter()
        .filter(|(v, o)| **v != ViewportId::ROOT && o.viewport_ui_cb.is_some())
        .map(|(v, _)| *v)
        .collect()
}

#[test]
fn the_calibration_focus_opens_in_its_own_window() {
    let (dir, picture) = chart_picture("calibrate-window");
    let (shell, _setup) = shell();
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.ctx.set_embed_viewports(false);
    h.state_mut().draw_frame(true);
    h.run();
    assert!(declared(&h).is_empty(), "no window but the main one");
    h.state_mut()
        .run(
            CALIBRATE_COMMAND,
            json!({ "path": picture, "corners": CORNERS }),
            Origin::User,
        )
        .unwrap();
    h.run_steps(3);
    let windows = declared(&h);
    assert_eq!(windows.len(), 1, "the focus's own window: {windows:?}");
    let app = h.state().app().handle().clone();
    assert_eq!(
        app.window_viewport(&WindowId::new(CALIBRATE_WINDOW)),
        Some(windows[0])
    );
    // The dry run ran off the main window's pass, on the corners given.
    settle(&mut h);
    let s = h.state().calibration_state();
    assert!(s["report"]["after"]["mean"].as_f64().unwrap() < 1.0, "{s}");
    // Closed with its command's window: the focus closes, the main stays.
    app.close_window(&WindowId::new(CALIBRATE_WINDOW));
    h.run_steps(3);
    assert!(declared(&h).is_empty());
    assert_eq!(h.state().calibration_state()["open"], false);
    let _ = std::fs::remove_dir_all(&dir);
}

/// While another writer holds the vault, the focus's asks wait off the
/// frame: frames go on, the window says it waits, and the dry run's
/// report and a save land once the vault is released.
///
/// A fact, not a time: the writer is this test's thread, which also runs
/// the frames, so a frame that waited on the vault would never end, and
/// one that asked it on the frame's thread fails at once ([`Held`]). That
/// frames end while it is held, the asks waiting off the frame for it,
/// is the proof; a frame's duration would only measure the machine's load.
#[test]
fn the_calibration_focus_waits_off_the_frame_while_the_vault_is_held() {
    use std::sync::atomic::Ordering::SeqCst;
    let (dir, picture) = chart_picture("calibrate-held");
    let held = Arc::new(std::sync::Mutex::new(()));
    let probe = Arc::new(Probe::default());
    probe.frame.set(std::thread::current().id()).unwrap();
    let (shell, setup) = shell_held(held.clone(), probe.clone());
    let mut h = headless::harness(shell, vec2(1400.0, 900.0));
    h.run();
    // Frames while the writer holds the vault, until `n` asks wait for it
    // off the frame (within a minute: a deadline, not a measure).
    let held_frames = |h: &mut Harness<'_, Shell>, n: usize| {
        let end = std::time::Instant::now() + std::time::Duration::from_mins(1);
        h.run();
        while probe.waited.load(SeqCst) < n {
            assert!(
                std::time::Instant::now() < end,
                "no ask waits for the vault"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.step();
        }
        h.run();
        assert_eq!(probe.on_frame.load(SeqCst), 0, "a frame asked the vault");
    };
    let writer = held.lock().unwrap();
    h.state_mut()
        .run(
            CALIBRATE_COMMAND,
            json!({ "path": picture, "corners": CORNERS }),
            Origin::User,
        )
        .unwrap();
    held_frames(&mut h, 1);
    let s = state(&h);
    assert_eq!(
        (s["open"].clone(), s["busy"].clone()),
        (json!(true), json!(true)),
        "{s}"
    );
    assert!(s["report"].is_null(), "{s}");
    assert!(
        h.query_all_by_label_contains("Waiting for the library")
            .next()
            .is_some()
    );
    drop(writer);
    settle(&mut h);
    let s = state(&h);
    assert!(s["report"]["after"]["mean"].as_f64().unwrap() < 1.0, "{s}");

    // Saved while held: it lands as the person's step once released.
    let writer = held.lock().unwrap();
    h.query(field("Profile name")).unwrap().focus();
    h.run();
    h.query(field("Profile name")).unwrap().type_text("Held");
    h.run();
    let waited = probe.waited.load(SeqCst);
    h.get_by_label("Save the profile").click();
    held_frames(&mut h, waited + 1);
    assert_eq!(state(&h)["busy"], true);
    assert!(setup.history.line().undo.is_empty());
    drop(writer);
    settle(&mut h);
    assert_eq!(probe.on_frame.load(SeqCst), 0, "a frame asked the vault");
    assert_eq!(setup.vault.calibration_profiles().unwrap().len(), 1);
    assert_eq!(state(&h)["profiles"][0]["name"], "Held");
    assert_eq!(
        setup.history.line().undo[0].label.text,
        "Save the calibration profile “Held”"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The Calibration focus, as `tests/snapshots/calibrate-focus-*.png`
/// keep it (regenerated by the box's `gui-snapshots` job with
/// `test=calibrate_focus`): opened with no shot, then on a chart shot
/// solved, a profile saved, the patches' table at the report's foot. The shot is
/// in a folder named the same each run, as its path shows.
#[test]
fn calibrate_focus_snapshots() {
    use crate::shot::Shots as _;

    let (dir, picture) = chart_picture_in(std::env::temp_dir().join("helios-calibrate-shots"));
    let (shell, _setup) = shell();
    let mut h = headless::harness(shell, vec2(1400.0, 900.0));
    h.run();
    h.state_mut()
        .run(CALIBRATE_COMMAND, json!({}), Origin::User)
        .unwrap();
    settle(&mut h);
    let title = "Calibrate camera colour";
    let mut results = egui_kittest::SnapshotResults::new();
    results.add(h.try_window_shot("calibrate-focus-empty-pop-dark-1x", title));
    h.state_mut()
        .run(
            CALIBRATE_COMMAND,
            json!({ "path": picture, "corners": CORNERS }),
            Origin::User,
        )
        .unwrap();
    settle(&mut h);
    h.query(field("Profile name")).unwrap().focus();
    h.run();
    h.query(field("Profile name")).unwrap().type_text("Studio");
    h.run();
    h.get_by_label("Save the profile").click();
    settle(&mut h);
    results.add(h.try_window_shot("calibrate-focus-solved-pop-dark-1x", title));
    drop(results);
    let _ = std::fs::remove_dir_all(&dir);
}

/// One pass of a window's own OS window (egui's deferred viewport), as
/// eframe runs it apart from the main window's: no input.
fn window_pass(h: &mut Harness<'static, Shell>, window: ViewportId) -> egui::FullOutput {
    use egui::{RawInput, Rect, ViewportInfo};
    let cb = h.output().viewport_output[&window]
        .viewport_ui_cb
        .clone()
        .expect("the window is declared by the main window's last pass");
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 700.0));
    let mut input = RawInput {
        viewport_id: window,
        screen_rect: Some(rect),
        time: Some(h.ctx.input(|i| i.time) + 1.0 / 60.0),
        ..Default::default()
    };
    input.viewports.insert(
        window,
        ViewportInfo {
            inner_rect: Some(rect),
            ..Default::default()
        },
    );
    input
        .viewports
        .insert(ViewportId::ROOT, ViewportInfo::default());
    let mut out = h.ctx.run_ui(input, |ui| cb(ui));
    out.textures_delta.clear();
    out
}

/// Whether `out` asks for a pass of `window` at once.
fn asks(out: &egui::FullOutput, window: ViewportId) -> bool {
    out.viewport_output
        .get(&window)
        .is_some_and(|o| o.repaint_delay == std::time::Duration::ZERO)
}

/// The windows' passes run as a runner would, until neither asks one
/// after a main window's pass.
fn quiet(h: &mut Harness<'static, Shell>, windows: &[ViewportId]) {
    for _ in 0..20 {
        for &window in windows {
            let mut again = asks(h.output(), window);
            let mut passes = 0;
            while again {
                passes += 1;
                assert!(passes <= 8, "window {window:?} keeps asking passes");
                again = asks(&window_pass(h, window), window);
            }
        }
        h.step();
        if !windows.iter().any(|w| asks(h.output(), *w)) {
            return;
        }
    }
    panic!("the windows keep asking passes");
}

/// What a window's listener hears wakes that window and no other: with
/// the Library and calibration windows open in OS windows of their own,
/// `helios.library.window.news` said from another thread (thumbnails,
/// renders) asks for the Library window's pass only, and
/// `helios.calibrate.window.news` (an answer landed) the calibration
/// window's only. No hand repaint of either viewport.
#[test]
fn news_heard_for_a_window_wake_that_window_and_not_the_others() {
    use helios_gui::shell::{CalibrateNews, LIBRARY_WINDOW, LIBRARY_WINDOW_COMMAND, LibraryNews};
    let (dir, picture) = chart_picture("calibrate-window-news");
    let (shell, _setup) = shell();
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.ctx.set_embed_viewports(false);
    h.state_mut().draw_frame(true);
    h.run();
    h.state_mut()
        .run(
            CALIBRATE_COMMAND,
            json!({ "path": picture, "corners": CORNERS }),
            Origin::User,
        )
        .unwrap();
    h.run_steps(3);
    settle(&mut h);
    h.state_mut()
        .run(LIBRARY_WINDOW_COMMAND, Value::Null, Origin::User)
        .unwrap();
    h.run_steps(3);
    let app = h.state().app().handle().clone();
    let library = app
        .window_viewport(&WindowId::new(LIBRARY_WINDOW))
        .expect("the Library window open");
    let calibrate = app
        .window_viewport(&WindowId::new(CALIBRATE_WINDOW))
        .expect("the calibration window open");
    assert_ne!(library, calibrate);
    let windows = [library, calibrate];
    quiet(&mut h, &windows);

    let bus = app.bus();
    let out = std::thread::spawn(move || bus.alter::<LibraryNews>((), ()))
        .join()
        .unwrap();
    assert_eq!(
        out.deferred,
        ["helios.library.window"],
        "queued for the interface's thread"
    );
    // The main window's pass runs it, and asks for the Library window's.
    h.step();
    assert!(asks(h.output(), library), "the Library window's pass asked");
    assert!(
        !asks(h.output(), calibrate),
        "the calibration window woken by the Library's news"
    );
    quiet(&mut h, &windows);

    let bus = app.bus();
    let out = std::thread::spawn(move || bus.alter::<CalibrateNews>((), ()))
        .join()
        .unwrap();
    assert_eq!(out.deferred, ["helios.calibrate.window"]);
    h.step();
    assert!(
        asks(h.output(), calibrate),
        "the calibration window's pass asked"
    );
    assert!(
        !asks(h.output(), library),
        "the Library window woken by the calibration's news"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
