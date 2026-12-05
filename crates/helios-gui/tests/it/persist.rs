//! The library and the vault behind it: what the user changes is written
//! as field commands, a failed write puts the stored value back on screen,
//! and other writers' changes show.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::host::Settle as _;
use helios_core::{Bus, ContentHash};
use helios_gui::persist::Persist;
use helios_gui::{Shell, helios_panels};
use helios_vault::fields::{Command, LABELS, RATING, REJECTED};
use helios_vault::{Image, ImageId, Store, Vault};
use helios_vault_sqlite::{Options, SqliteStore};
use serde_json::{Value, json};

fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "helios-gui-persist-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn id(n: u8) -> ImageId {
    ImageId(ContentHash([n; 32]))
}

/// A vault file with images 1 and 2.
fn vault_file(dir: &Path) -> PathBuf {
    let path = dir.join("vault.db");
    let mut store = SqliteStore::open(&path).unwrap();
    for n in [1, 2] {
        store
            .add_to_library(&Image {
                id: id(n),
                size: 10,
                partial: ContentHash([n; 32]),
            })
            .unwrap();
    }
    path
}

/// A shell whose library is filled from the vault at `path`, the first
/// image selected.
fn open(path: &Path, options: &Options) -> (Shell, Persist<SqliteStore>) {
    let mut shell = Shell::new(helios_panels(), None);
    let persist = Persist::new(
        SqliteStore::open_with(path, options).unwrap(),
        Arc::new(Bus::new()),
        crate::hooks(),
    );
    persist.fill_library(&mut shell).unwrap();
    shell.library_mut().select(0);
    (shell, persist)
}

fn stored(path: &Path, field: &str) -> Option<Value> {
    let v = Vault::new(SqliteStore::open(path).unwrap());
    v.fields_of(&[id(1)], &[field]).unwrap()[0]
        .get(field)
        .cloned()
}

#[test]
fn a_label_toggled_from_a_stale_view_keeps_the_label_another_writer_added() {
    let dir = scratch("stale-label");
    let path = vault_file(&dir);
    let (mut shell, mut persist) = open(&path, &Options::default());
    assert!(shell.library().entries[0].labels.is_empty());
    // Another process labels the image red; this library still shows no
    // label.
    let other = Vault::new(SqliteStore::open(&path).unwrap());
    other
        .apply(&[Command::add(id(1), LABELS, "red")], "agent", None, 1)
        .unwrap();
    assert!(shell.library().entries[0].labels.is_empty(), "stale view");
    // The user toggles blue: one label added, red kept.
    shell.library_mut().toggle_label("blue").unwrap();
    persist.frame_settled(&mut shell, 2.0);
    assert_eq!(stored(&path, LABELS), Some(json!(["blue", "red"])));
    // And the library now shows both, read back from the vault.
    assert_eq!(shell.library().entries[0].labels, ["red", "blue"]);
    // Toggling blue again takes off blue only.
    shell.library_mut().toggle_label("blue").unwrap();
    persist.frame_settled(&mut shell, 3.0);
    assert_eq!(stored(&path, LABELS), Some(json!(["red"])));
    drop((shell, persist, other));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn taking_a_reject_back_restores_the_stars() {
    let dir = scratch("reject");
    let path = vault_file(&dir);
    let (mut shell, mut persist) = open(&path, &Options::default());
    shell.library_mut().rate(4).unwrap();
    persist.frame_settled(&mut shell, 1.0);
    shell.library_mut().toggle_reject().unwrap();
    persist.frame_settled(&mut shell, 2.0);
    assert_eq!(stored(&path, REJECTED), Some(json!(true)));
    assert_eq!(stored(&path, RATING), Some(json!(4)), "the stars stay");
    shell.library_mut().toggle_reject().unwrap();
    persist.frame_settled(&mut shell, 3.0);
    assert_eq!(stored(&path, REJECTED), None);
    assert_eq!(stored(&path, RATING), Some(json!(4)));
    let entry = shell.library().entries[0].clone();
    assert_eq!((entry.rating, entry.rejected), (4, false));
    // Reopened, the library shows what was saved.
    drop((shell, persist));
    let (shell, _persist) = open(&path, &Options::default());
    assert_eq!(shell.library().entries[0].rating, 4);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_failed_write_puts_the_stored_value_back_and_says_why() {
    let dir = scratch("failed");
    let path = vault_file(&dir);
    // A short busy timeout, so the blocked write gives up quickly.
    let options = Options {
        busy_timeout: Duration::from_millis(20),
        ..Options::default()
    };
    let (mut shell, mut persist) = open(&path, &options);
    shell.library_mut().rate(2).unwrap();
    persist.frame_settled(&mut shell, 1.0);
    assert_eq!(stored(&path, RATING), Some(json!(2)));
    // Another process holds the write lock: the next write fails.
    let mut blocker = SqliteStore::open(&path).unwrap();
    blocker.begin().unwrap();
    let steps = shell.library_history().line().undo.len();
    shell.library_mut().rate(5).unwrap();
    assert_eq!(shell.library().entries[0].rating, 5, "shown at once");
    persist.frame_settled(&mut shell, 2.0);
    let notes = shell.notices();
    let last = notes.last().expect("a notice says why");
    assert!(last.text.contains("Not saved"), "{}", last.text);
    assert!(
        last.text.contains("locked") || last.text.contains("busy"),
        "{}",
        last.text
    );
    assert_eq!(
        shell.library().entries[0].rating,
        2,
        "the grid shows the stored value again"
    );
    assert_eq!(
        shell.library_history().line().undo.len(),
        steps,
        "a failed write leaves no history step"
    );
    blocker.rollback().unwrap();
    assert_eq!(stored(&path, RATING), Some(json!(2)));
    drop((shell, persist, blocker));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_change_by_another_writer_on_the_bus_shows_in_the_library() {
    let dir = scratch("events");
    let path = vault_file(&dir);
    let (mut shell, mut persist) = open(&path, &Options::default());
    // An agent in this process, writing through its own handle on the
    // same bus.
    let agent = Vault::new(SqliteStore::open(&path).unwrap()).with_bus(persist.bus().clone());
    agent
        .apply(
            &[
                Command::set(id(2), RATING, json!(3)),
                Command::add(id(2), LABELS, "green"),
            ],
            "agent",
            None,
            1,
        )
        .unwrap();
    persist.frame_settled(&mut shell, 2.0);
    let entry = shell
        .library()
        .entries
        .iter()
        .find(|e| e.id == id(2).hex())
        .cloned()
        .unwrap();
    assert_eq!(entry.rating, 3);
    assert_eq!(entry.labels, ["green"]);
    drop((shell, persist, agent));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A source and an exposure node: the network the viewport shows.
fn network() -> (helios_core::Graph, helios_core::NodeId) {
    let mut g = helios_core::Graph::new();
    let src = g.add_source(
        "source",
        helios_core::Image::from_fn(helios_core::Region::sized(16, 8), 4, |_, _, _| 0.25),
    );
    let exp = g
        .add_module(
            "exposure",
            helios_core::ModuleRef::new(helios_modules::exposure::Exposure),
            &helios_core::Params::new(),
        )
        .unwrap();
    g.connect(src, "image", exp, "input").unwrap();
    (g, exp)
}

const EV: &str = "node/exposure/exposure";

fn set(shell: &Shell, ev: f64, gesture: Option<helios_values::GestureId>) {
    let mut set = helios_values::Set::new(
        EV,
        helios_values::Change::To(helios_core::Value::Float(ev)),
        helios_shell::commands::Origin::User,
    );
    if let Some(g) = gesture {
        set = set.gesture(g);
    }
    shell.values().lock().unwrap().set(set).unwrap();
}

fn shown(shell: &Shell) -> f64 {
    shell
        .values()
        .lock()
        .unwrap()
        .get(EV)
        .unwrap()
        .value
        .as_f64()
        .unwrap()
}

fn saved(bus: &Bus) -> Vec<(u64, String)> {
    bus.since(0)
        .into_iter()
        .filter(|e| e.kind == "helios.edit.saved")
        .map(|e| {
            (
                e.payload["step"].as_u64().unwrap(),
                e.payload["label"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[test]
fn each_edit_step_is_a_version_and_reopening_loads_the_head() {
    use helios_shell::commands::Origin;
    let dir = scratch("edit");
    let path = vault_file(&dir);
    let mut shell = Shell::new(helios_panels(), None);
    let mut persist = Persist::new(
        SqliteStore::open(&path).unwrap(),
        Arc::new(Bus::new()),
        crate::hooks(),
    );
    let (graph, exp) = network();
    assert!(
        persist
            .open_image(&mut shell, id(1), graph, exp, "output")
            .unwrap()
            .is_none()
    );
    // One write, one step, committed (#5258 R7: else the drag of the
    // same module would amend it).
    set(&shell, 1.0, None);
    persist.frame_settled(&mut shell, 10.0);
    assert!(shell.values().lock().unwrap().seal());
    // A drag: saved while it goes, every FLUSH_SECONDS, then at its end.
    let drag = shell
        .values()
        .lock()
        .unwrap()
        .begin_gesture(Origin::User, "drag exposure");
    set(&shell, 1.2, Some(drag));
    persist.frame_settled(&mut shell, 10.2);
    set(&shell, 1.4, Some(drag));
    persist.frame_settled(&mut shell, 10.5);
    assert_eq!(saved(persist.bus()).len(), 1, "not yet a second");
    persist.frame_settled(&mut shell, 11.3);
    set(&shell, 1.6, Some(drag));
    shell.values().lock().unwrap().end(drag);
    persist.frame_settled(&mut shell, 11.4);
    // Undo and redo are steps too.
    shell.values().lock().unwrap().undo(&Origin::User).unwrap();
    persist.frame_settled(&mut shell, 12.0);
    assert!((shown(&shell) - 1.0).abs() < 1e-9);
    shell.values().lock().unwrap().redo(&Origin::User).unwrap();
    persist.frame_settled(&mut shell, 13.0);
    // A frame with no step saves nothing.
    persist.frame_settled(&mut shell, 14.0);
    assert_eq!(
        saved(persist.bus()),
        [
            (1, format!("set {EV}")),
            (2, "drag exposure (in progress)".into()),
            (3, "drag exposure".into()),
            (4, "undo drag exposure".into()),
            (5, "redo drag exposure".into()),
        ]
    );
    let vault = persist.vault().clone();
    let history: Vec<_> = vault
        .versions(&id(1))
        .unwrap()
        .into_iter()
        .map(|v| v.label.unwrap())
        .collect();
    assert_eq!(history.len(), 5);
    assert_eq!(vault.heads(&id(1)).unwrap().len(), 1, "one line of history");
    // Each version says what kind of step it was (#5258 R5), and the
    // undo history comes back from them: two steps, none undone.
    {
        use helios_vault::edit_steps::{StepKind, rebuild};
        let head = vault.heads(&id(1)).unwrap()[0].id;
        let line = vault.history(&head).unwrap();
        let kinds: Vec<_> = line.iter().map(StepKind::of).collect();
        assert_eq!(
            kinds,
            [
                StepKind::Do,
                StepKind::Progress,
                StepKind::Do,
                StepKind::Undo,
                StepKind::Redo
            ]
        );
        let rebuilt = rebuild(&line);
        let labels: Vec<_> = rebuilt
            .undo()
            .iter()
            .map(|s| s.version.label.as_deref().unwrap())
            .collect();
        assert_eq!(labels, [format!("set {EV}").as_str(), "drag exposure"]);
        assert!(rebuilt.redo().is_empty());
    }
    drop((shell, persist, vault));

    // Reopened: the viewport's network has the head's values.
    let mut shell = Shell::new(helios_panels(), None);
    let mut persist = Persist::new(
        SqliteStore::open(&path).unwrap(),
        Arc::new(Bus::new()),
        crate::hooks(),
    );
    let (graph, exp) = network();
    let head = persist
        .open_image(&mut shell, id(1), graph, exp, "output")
        .unwrap()
        .unwrap();
    assert_eq!(head.label.as_deref(), Some("redo drag exposure"));
    assert!((shown(&shell) - 1.6).abs() < 1e-9, "{}", shown(&shell));
    // Its undo history is back, rebuilt from the versions (#5522), read
    // off the frame: installed once the node answered.
    assert!(shell.values().lock().unwrap().undo_steps().is_empty());
    persist.settle(&mut shell);
    let labels: Vec<String> = shell
        .values()
        .lock()
        .unwrap()
        .undo_steps()
        .iter()
        .map(|s| s.label.clone())
        .collect();
    assert_eq!(labels, [format!("set {EV}"), "drag exposure".into()]);
    // And the next step continues it.
    set(&shell, 0.5, None);
    persist.frame_settled(&mut shell, 20.0);
    let next = persist.vault().heads(&id(1)).unwrap();
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].parents, [head.id]);
    // Ctrl+Z walks back the new step, then those made before the
    // restart.
    let undo = |shell: &Shell| {
        shell.values().lock().unwrap().undo(&Origin::User).unwrap();
    };
    undo(&shell);
    assert!((shown(&shell) - 1.6).abs() < 1e-9, "{}", shown(&shell));
    undo(&shell);
    assert!((shown(&shell) - 1.0).abs() < 1e-9, "{}", shown(&shell));
    assert_eq!(shell.values().lock().unwrap().undo_steps().len(), 1);
    drop((shell, persist));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn writes_amending_one_step_are_marked_and_rebuilt_as_one() {
    // #5258 R7: three writes to the exposure are one open step; each is
    // saved, the second and third marked `amend`, and the history
    // rebuilt after a restart has the one step.
    use helios_shell::commands::Origin;
    use helios_vault::edit_steps::{StepKind, rebuild};
    let dir = scratch("amend");
    let path = vault_file(&dir);
    let mut shell = Shell::new(helios_panels(), None);
    let mut persist = Persist::new(
        SqliteStore::open(&path).unwrap(),
        Arc::new(Bus::new()),
        crate::hooks(),
    );
    let (graph, exp) = network();
    persist
        .open_image(&mut shell, id(1), graph, exp, "output")
        .unwrap();
    // Two writes between two saves: the first save is a step of its own.
    set(&shell, 0.5, None);
    set(&shell, 1.0, None);
    persist.frame_settled(&mut shell, 10.0);
    set(&shell, 1.2, None);
    persist.frame_settled(&mut shell, 11.0);
    set(&shell, 1.4, None);
    persist.frame_settled(&mut shell, 12.0);
    let vault = persist.vault().clone();
    let head = vault.heads(&id(1)).unwrap()[0].id;
    let line = vault.history(&head).unwrap();
    let kinds: Vec<_> = line.iter().map(StepKind::of).collect();
    assert_eq!(kinds, [StepKind::Do, StepKind::Amend, StepKind::Amend]);
    let rebuilt = rebuild(&line);
    assert_eq!(rebuilt.undo().len(), 1, "one step");
    assert_eq!(rebuilt.undo()[0].before, None, "from the unedited image");
    drop((shell, persist, vault));

    let mut shell = Shell::new(helios_panels(), None);
    let mut persist = Persist::new(
        SqliteStore::open(&path).unwrap(),
        Arc::new(Bus::new()),
        crate::hooks(),
    );
    let (graph, exp) = network();
    persist
        .open_image(&mut shell, id(1), graph, exp, "output")
        .unwrap();
    assert!((shown(&shell) - 1.4).abs() < 1e-9, "{}", shown(&shell));
    // The history is rebuilt off the frame: installed once the node
    // answered.
    persist.settle(&mut shell);
    assert_eq!(shell.values().lock().unwrap().undo_steps().len(), 1);
    shell.values().lock().unwrap().undo(&Origin::User).unwrap();
    assert!(shell.values().lock().unwrap().undo_steps().is_empty());
    drop((shell, persist));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The edit's steps go through the desktop's node: while another writer
/// holds the vault file locked, the frames that save them do not wait for
/// it; once it lets go, they are written in order, one line of history.
#[test]
fn a_vault_held_locked_does_not_delay_the_frames_saving_the_edit() {
    let dir = scratch("edit-held");
    let path = vault_file(&dir);
    let mut shell = Shell::new(helios_panels(), None);
    let mut persist = Persist::new(
        SqliteStore::open(&path).unwrap(),
        Arc::new(Bus::new()),
        crate::hooks(),
    );
    let (graph, exp) = network();
    persist
        .open_image(&mut shell, id(1), graph, exp, "output")
        .unwrap();
    set(&shell, 1.0, None);
    persist.frame_settled(&mut shell, 1.0);

    // Another writer holds the vault's file.
    let mut other = SqliteStore::open(&path).unwrap();
    other.begin().unwrap();
    let mut slowest = Duration::ZERO;
    for (i, ev) in [1.5, 2.0, 2.5].into_iter().enumerate() {
        set(&shell, ev, None);
        let started = std::time::Instant::now();
        persist.frame(&mut shell, 2.0 + i as f64);
        slowest = slowest.max(started.elapsed());
    }
    assert!(
        persist.busy(),
        "the steps wait for the vault, not the frame"
    );
    assert!(
        slowest < Duration::from_secs(1),
        "a frame waited {slowest:?} for the vault"
    );

    // Let go: every step written, each continuing the one before.
    other.rollback().unwrap();
    drop(other);
    persist.settle(&mut shell);
    let vault = persist.vault().clone();
    assert_eq!(vault.versions(&id(1)).unwrap().len(), 4);
    let heads = vault.heads(&id(1)).unwrap();
    assert_eq!(heads.len(), 1, "one line of history");
    assert_eq!(Some(heads[0].id), persist.session().unwrap().head());
    drop((shell, persist, vault));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A step the node cannot write is said, and the session goes back to
/// the head the vault holds: the next step continues it.
#[test]
fn an_edit_step_refused_is_said_and_the_next_continues_the_stored_head() {
    let dir = scratch("edit-refused");
    let path = vault_file(&dir);
    let options = Options {
        busy_timeout: Duration::from_millis(20),
        ..Options::default()
    };
    let mut shell = Shell::new(helios_panels(), None);
    let mut persist = Persist::new(
        SqliteStore::open_with(&path, &options).unwrap(),
        Arc::new(Bus::new()),
        crate::hooks(),
    );
    let (graph, exp) = network();
    persist
        .open_image(&mut shell, id(1), graph, exp, "output")
        .unwrap();
    set(&shell, 1.0, None);
    persist.frame_settled(&mut shell, 1.0);
    let stored = persist.session().unwrap().head();

    let mut blocker = SqliteStore::open(&path).unwrap();
    blocker.begin().unwrap();
    set(&shell, 2.0, None);
    persist.frame_settled(&mut shell, 2.0);
    let last = shell
        .notices()
        .last()
        .expect("a notice says why")
        .text
        .clone();
    assert!(last.contains("The edit was not saved"), "{last}");
    assert_eq!(persist.session().unwrap().head(), stored);
    blocker.rollback().unwrap();
    drop(blocker);

    set(&shell, 3.0, None);
    persist.frame_settled(&mut shell, 3.0);
    let heads = persist.vault().heads(&id(1)).unwrap();
    assert_eq!(heads.len(), 1);
    assert_eq!(heads[0].parents, stored.into_iter().collect::<Vec<_>>());
    assert_eq!(persist.session().unwrap().head(), Some(heads[0].id));
    drop((shell, persist));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ctrl_z_undoes_a_drag_as_a_version_redo_replays_it_and_a_drag_going_on_stops_it() {
    use egui::{Key, Modifiers};
    use helios_shell::commands::Origin;
    let dir = scratch("undo");
    let path = vault_file(&dir);
    let mut shell = Shell::new(helios_panels(), None);
    let mut persist = Persist::new(
        SqliteStore::open(&path).unwrap(),
        Arc::new(Bus::new()),
        crate::hooks(),
    );
    let (graph, exp) = network();
    persist
        .open_image(&mut shell, id(1), graph, exp, "output")
        .unwrap();
    let start = shown(&shell);
    let drag = shell
        .values()
        .lock()
        .unwrap()
        .begin_gesture(Origin::User, "drag exposure");
    set(&shell, start + 1.5, Some(drag));
    shell.values().lock().unwrap().end(drag);
    persist.frame_settled(&mut shell, 10.0);
    let mut h = helios_gui::headless::harness(shell, egui::vec2(1280.0, 800.0));
    h.settle();
    // Ctrl+Z goes to the focused view's history (egui-pop's focus
    // routing), so the image's view takes the focus, as a click does.
    h.state_mut()
        .run(
            "helios.viewport.focus",
            serde_json::Value::Null,
            Origin::User,
        )
        .unwrap();
    h.settle();
    // Edit > Undo names the step it would take back.
    let undo = h
        .state()
        .app()
        .handle()
        .command(&egui_pop::api::app::CMD_UNDO)
        .unwrap();
    assert_eq!(
        h.state().app().handle().command_title(&undo),
        // A one-value step reads as the edit (#5202), not the gesture's name.
        "Undo Exposure +1.50 EV"
    );
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.settle();
    assert!((shown(h.state()) - start).abs() < 1e-9, "the drag undone");
    persist.frame_settled(h.state_mut(), 11.0);
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    h.settle();
    assert!((shown(h.state()) - (start + 1.5)).abs() < 1e-9, "redone");
    persist.frame_settled(h.state_mut(), 12.0);
    assert_eq!(
        saved(persist.bus()),
        [
            (1, "drag exposure".into()),
            (2, "undo drag exposure".into()),
            (3, "redo drag exposure".into()),
        ]
    );
    // A drag going on: the undo is vetoed, the value stays, and the
    // journal says why.
    let before = h.state().app().handle().last_event();
    let drag = h
        .state()
        .values()
        .lock()
        .unwrap()
        .begin_gesture(Origin::User, "drag exposure");
    set(h.state(), start + 2.0, Some(drag));
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.settle();
    assert!((shown(h.state()) - (start + 2.0)).abs() < 1e-9);
    let failed = h
        .state()
        .app()
        .handle()
        .events_since(before)
        .into_iter()
        .find(|e| e.name == "edit.undo_failed")
        .expect("the veto is on the journal");
    assert_eq!(failed.data["reason"], "drag exposure is in progress");
    h.state().values().lock().unwrap().end(drag);
    drop((h, persist));
    let _ = std::fs::remove_dir_all(&dir);
}

/// An exposure through a mask holding one circle, `spot`: the blend is
/// what the viewport shows.
fn masked_network() -> (helios_core::Graph, helios_core::NodeId) {
    use helios_core::{ModuleRef, Params, Value as V};
    use helios_modules::masks::{MaskBlend, MaskCircle, MaskCombine};
    let (mut g, exp) = network();
    let src = g.find("source").unwrap();
    let mask = g
        .add_module("mask", ModuleRef::new(MaskCombine), &Params::new())
        .unwrap();
    let spot = g
        .add_module(
            "spot",
            ModuleRef::new(MaskCircle),
            &Params::new()
                .with("x", V::Float(8.0))
                .with("y", V::Float(4.0))
                .with("radius", V::Float(3.0)),
        )
        .unwrap();
    g.connect(spot, "mask", mask, "in0").unwrap();
    let blend = g
        .add_module("blend", ModuleRef::new(MaskBlend), &Params::new())
        .unwrap();
    g.connect(src, "image", blend, "input").unwrap();
    g.connect(exp, "output", blend, "processed").unwrap();
    g.connect(mask, "mask", blend, "mask").unwrap();
    (g, blend)
}

#[test]
fn mask_labels_and_locks_are_saved_with_the_edit() {
    use helios_gui::mask_tree;
    use helios_shell::commands::Origin;
    let dir = scratch("marks");
    let path = vault_file(&dir);
    let mut shell = Shell::new(helios_panels(), None);
    let mut persist = Persist::new(
        SqliteStore::open(&path).unwrap(),
        Arc::new(Bus::new()),
        crate::hooks(),
    );
    let (graph, blend) = masked_network();
    persist
        .open_image(&mut shell, id(1), graph, blend, "output")
        .unwrap();
    // The spot named and locked: two steps, saved with the edit.
    {
        let v = shell.viewport();
        let mut store = shell.values().lock().unwrap();
        let net = mask_tree::network(v.graph().unwrap(), &store, None);
        mask_tree::rename(&mut store, &net, "spot", "Face", &Origin::User).unwrap();
        mask_tree::set_locked(&mut store, &net, "spot", Some(true), &Origin::User).unwrap();
    }
    persist.frame_settled(&mut shell, 1.0);
    let heads = persist.vault().heads(&id(1)).unwrap();
    assert_eq!(
        heads[0].edit["marks"],
        json!({ "spot": { "label": "Face", "locked": true } })
    );
    drop((shell, persist));

    // Reopened: the spot has its label and its lock, their restore no
    // undo step of its own; the one step is the saved one, rebuilt from
    // the versions (#5522), which names and locks it.
    let mut shell = Shell::new(helios_panels(), None);
    let mut persist = Persist::new(
        SqliteStore::open(&path).unwrap(),
        Arc::new(Bus::new()),
        crate::hooks(),
    );
    let (graph, blend) = masked_network();
    persist
        .open_image(&mut shell, id(1), graph, blend, "output")
        .unwrap();
    persist.settle(&mut shell);
    {
        let store = shell.values().lock().unwrap();
        assert_eq!(mask_tree::label_of(&store, "spot").as_deref(), Some("Face"));
        assert!(mask_tree::is_locked(&store, "spot"));
        let steps = store.all_undo_steps();
        assert_eq!(steps.len(), 1, "{steps:?}");
        let paths = steps[0].paths();
        assert!(
            paths.iter().any(|p| p.starts_with("label/"))
                && paths.iter().any(|p| p.starts_with("lock/")),
            "{paths:?}"
        );
    }
    // Another image opened in this shell does not take them.
    let (graph, blend) = masked_network();
    persist
        .open_image(&mut shell, id(2), graph, blend, "output")
        .unwrap();
    {
        let store = shell.values().lock().unwrap();
        assert_eq!(mask_tree::label_of(&store, "spot"), None);
        assert!(!mask_tree::is_locked(&store, "spot"));
    }
    drop((shell, persist));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_library_read_on_another_thread_shows_as_one_filled_in_place() {
    let dir = scratch("read-elsewhere");
    let path = vault_file(&dir);
    let (filled, _) = open(&path, &Options::default());
    let mut shell = Shell::new(helios_panels(), None);
    let persist = Persist::new(
        SqliteStore::open(&path).unwrap(),
        Arc::new(Bus::new()),
        crate::hooks(),
    );
    let reader = persist.reader();
    // Read as the desktop reads it while its window opens.
    let rows = std::thread::spawn(move || {
        helios_gui::persist::read_library(&reader, helios_gui::library::DEFAULT_SORT)
    })
    .join()
    .unwrap()
    .unwrap();
    assert_eq!(rows.len(), 2);
    persist.show_library(&mut shell, rows).unwrap();
    assert_eq!(shell.library().entries, filled.library().entries);
    drop((filled, shell, persist));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Opens image `n` of the vault through the exposure network.
fn open_exposure(shell: &mut Shell, persist: &mut Persist<SqliteStore>, n: u8) {
    let (graph, exp) = network();
    persist
        .open_image(shell, id(n), graph, exp, "output")
        .unwrap();
}

#[test]
fn opening_another_image_leaves_the_undo_steps_of_the_first_behind() {
    use helios_shell::commands::Origin;
    let dir = scratch("switch");
    let path = vault_file(&dir);
    let mut shell = Shell::new(helios_panels(), None);
    let mut persist = Persist::new(
        SqliteStore::open(&path).unwrap(),
        Arc::new(Bus::new()),
        crate::hooks(),
    );
    open_exposure(&mut shell, &mut persist, 1);
    let start = shown(&shell);
    set(&shell, start + 1.0, None);
    persist.frame_settled(&mut shell, 10.0);
    set(&shell, start + 2.0, None);
    persist.frame_settled(&mut shell, 11.0);
    // The second image goes through the same network: the same paths.
    open_exposure(&mut shell, &mut persist, 2);
    assert!((shown(&shell) - start).abs() < 1e-9);
    {
        let mut store = shell.values().lock().unwrap();
        assert!(store.all_undo_steps().is_empty(), "the first image's steps");
        assert_eq!(store.undo(&Origin::User).unwrap(), None, "nothing to undo");
    }
    assert!(
        (shown(&shell) - start).abs() < 1e-9,
        "the first image's value written into the second: {}",
        shown(&shell)
    );
    persist.frame_settled(&mut shell, 12.0);
    assert!(persist.vault().versions(&id(2)).unwrap().is_empty());
    drop((shell, persist));
    let _ = std::fs::remove_dir_all(&dir);
}

fn set_by(shell: &Shell, ev: f64, origin: helios_shell::commands::Origin) {
    shell
        .values()
        .lock()
        .unwrap()
        .set(helios_values::Set::new(
            EV,
            helios_values::Change::To(helios_core::Value::Float(ev)),
            origin,
        ))
        .unwrap();
}

#[test]
fn each_version_names_who_made_its_step() {
    use helios_shell::commands::Origin;
    let dir = scratch("origin");
    let path = vault_file(&dir);
    let mut shell = Shell::new(helios_panels(), None);
    let mut persist = Persist::new(
        SqliteStore::open(&path).unwrap(),
        Arc::new(Bus::new()),
        crate::hooks(),
    );
    open_exposure(&mut shell, &mut persist, 1);
    let start = shown(&shell);
    // An agent's write, then the user's undo of it.
    set_by(&shell, start + 1.0, Origin::Agent("retouch".into()));
    persist.frame_settled(&mut shell, 10.0);
    shell.values().lock().unwrap().undo(&Origin::User).unwrap();
    persist.frame_settled(&mut shell, 11.0);
    // A script's drag, saved while it goes and at its end.
    let drag = shell
        .values()
        .lock()
        .unwrap()
        .begin_gesture(Origin::Script("ramp".into()), "drag exposure");
    set(&shell, start + 0.5, Some(drag));
    persist.frame_settled(&mut shell, 12.0);
    persist.frame_settled(&mut shell, 13.5);
    shell.values().lock().unwrap().end(drag);
    persist.frame_settled(&mut shell, 14.0);
    let vault = persist.vault().clone();
    let head = vault.heads(&id(1)).unwrap().remove(0);
    let history: Vec<(String, String)> = vault
        .history(&head.id)
        .unwrap()
        .into_iter()
        .map(|v| (v.label.unwrap_or_default(), v.origin))
        .collect();
    assert_eq!(
        history,
        [
            (format!("set {EV}"), "agent:retouch".to_string()),
            (format!("undo set {EV}"), "user".to_string()),
            ("drag exposure (in progress)".into(), "script:ramp".into()),
            ("drag exposure".into(), "script:ramp".into()),
        ]
    );
    // And the bus says the same.
    let origins: Vec<String> = persist
        .bus()
        .since(0)
        .into_iter()
        .filter(|e| e.kind == "helios.edit.saved")
        .map(|e| e.payload["origin"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        origins,
        ["agent:retouch", "user", "script:ramp", "script:ramp"]
    );
    drop((shell, persist, vault));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_long_drag_cancelled_saves_the_values_it_put_back() {
    use helios_shell::commands::Origin;
    let dir = scratch("cancel");
    let path = vault_file(&dir);
    let mut shell = Shell::new(helios_panels(), None);
    let mut persist = Persist::new(
        SqliteStore::open(&path).unwrap(),
        Arc::new(Bus::new()),
        crate::hooks(),
    );
    open_exposure(&mut shell, &mut persist, 1);
    let start = shown(&shell);
    set(&shell, start + 0.5, None);
    persist.frame_settled(&mut shell, 10.0);
    // A drag held for more than a second: saved in progress.
    let drag = shell
        .values()
        .lock()
        .unwrap()
        .begin_gesture(Origin::User, "drag exposure");
    set(&shell, start + 1.5, Some(drag));
    persist.frame_settled(&mut shell, 10.2);
    persist.frame_settled(&mut shell, 11.5);
    assert_eq!(saved(persist.bus()).len(), 2, "the drag in progress");
    // Escape: the value goes back, and that is what the vault keeps.
    shell.values().lock().unwrap().cancel(drag);
    assert!((shown(&shell) - (start + 0.5)).abs() < 1e-9);
    persist.frame_settled(&mut shell, 11.6);
    persist.frame_settled(&mut shell, 12.0);
    assert_eq!(
        saved(persist.bus()),
        [
            (1, format!("set {EV}")),
            (2, "drag exposure (in progress)".into()),
            (3, "drag exposure (cancelled)".into()),
        ]
    );
    drop((shell, persist));

    // Quit at that moment, reopen: the drag is not the latest edit.
    let mut shell = Shell::new(helios_panels(), None);
    let mut persist = Persist::new(
        SqliteStore::open(&path).unwrap(),
        Arc::new(Bus::new()),
        crate::hooks(),
    );
    open_exposure(&mut shell, &mut persist, 1);
    assert!(
        (shown(&shell) - (start + 0.5)).abs() < 1e-9,
        "the cancelled drag came back: {}",
        shown(&shell)
    );
    drop((shell, persist));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_network_changed_in_place_is_saved_with_its_new_nodes_and_without_the_old() {
    let dir = scratch("in-place");
    let path = vault_file(&dir);
    let mut shell = Shell::new(helios_panels(), None);
    let mut persist = Persist::new(
        SqliteStore::open(&path).unwrap(),
        Arc::new(Bus::new()),
        crate::hooks(),
    );
    let (graph, exp) = network();
    persist
        .open_image(&mut shell, id(1), graph.clone(), exp, "output")
        .unwrap();
    set(&shell, 1.0, None);
    persist.frame_settled(&mut shell, 10.0);
    // The network changed in place: `exposure` kept, `lift` added after
    // it.
    let mut next = graph.clone();
    let lift = next
        .add_module(
            "lift",
            helios_core::ModuleRef::new(helios_modules::exposure::Exposure),
            &helios_core::Params::new(),
        )
        .unwrap();
    next.connect(exp, "output", lift, "input").unwrap();
    {
        let mut store = shell.values().lock().unwrap();
        let before = shell.viewport().graph().unwrap().clone();
        let rebound = helios_values::rebind(
            &mut store,
            &before,
            &mut next,
            &helios_values::Keep::default(),
        )
        .unwrap();
        assert_eq!(rebound.bound, ["lift"], "only the new node bound");
    }
    shell
        .viewport_mut()
        .set_source(next, lift, "output")
        .unwrap();
    persist.follow_graph(&shell);
    persist.frame_settled(&mut shell, 11.0);
    let head = persist.vault().heads(&id(1)).unwrap().remove(0);
    let names: Vec<&str> = head.edit["modules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["exposure", "lift"], "saved with the new node");
    assert_eq!(
        head.edit["modules"][0]["params"]["exposure"],
        json!({ "float": 1.0 }),
        "the image's value kept"
    );
    // Back to the network without `lift`: its values stay in the store
    // for an undo, and are not saved.
    let (back, exp) = network();
    shell
        .viewport_mut()
        .set_source(back, exp, "output")
        .unwrap();
    persist.follow_graph(&shell);
    set(&shell, 1.5, None);
    persist.frame_settled(&mut shell, 12.0);
    assert!(
        shell
            .values()
            .lock()
            .unwrap()
            .get("node/lift/exposure")
            .is_some()
    );
    let head = persist.vault().heads(&id(1)).unwrap().remove(0);
    assert_eq!(head.edit["modules"].as_array().unwrap().len(), 1);
    drop((shell, persist));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The Compare panel's render of an image's head version is made again
/// when the edit changes: once a gesture ends, not at each save while a
/// drag goes on.
#[test]
fn a_drag_makes_compare_render_again_once_at_its_end() {
    use helios_gui::head_render::HeadRender;
    use helios_gui::library::Entry;
    use helios_shell::commands::Origin;
    let dir = scratch("compare");
    let path = vault_file(&dir);
    let mut shell = Shell::new(helios_panels(), None);
    let mut persist = Persist::new(
        SqliteStore::open(&path).unwrap(),
        Arc::new(Bus::new()),
        crate::hooks(),
    );
    open_exposure(&mut shell, &mut persist, 1);
    let key = id(1).hex();
    shell.library_mut().set_entries(vec![Entry {
        id: key.clone(),
        name: "a.cr2".into(),
        ..Entry::default()
    }]);
    let ctx = egui::Context::default();
    let land = |shell: &Shell, version: &str| {
        let mut library = shell.library_mut();
        library.ask_heads(std::slice::from_ref(&key), 600);
        assert_eq!(library.take_head_requests(), [(key.clone(), 600)]);
        library.head_sink().send(HeadRender {
            id: key.clone(),
            version: Some(version.into()),
            size: 600,
            image: Ok(helios_core::Image::from_fn(
                helios_core::Region::sized(4, 4),
                4,
                |_, _, _| 0.5,
            )),
            full: None,
        });
        assert!(library.receive_heads(&ctx));
    };
    let asked = |shell: &Shell| {
        let mut library = shell.library_mut();
        library.ask_heads(std::slice::from_ref(&key), 600);
        library.take_head_requests().len()
    };
    land(&shell, "v1");
    // A drag of many frames, saved in progress every FLUSH_SECONDS.
    let start = shown(&shell);
    let drag = shell
        .values()
        .lock()
        .unwrap()
        .begin_gesture(Origin::User, "drag exposure");
    for frame in 0..12_u32 {
        set(&shell, start + 0.1 * f64::from(frame + 1), Some(drag));
        persist.frame_settled(&mut shell, 10.0 + 0.5 * f64::from(frame));
        assert_eq!(asked(&shell), 0, "frame {frame}: rendered while dragging");
    }
    assert!(
        saved(persist.bus()).len() > 2,
        "saved in progress: {:?}",
        saved(persist.bus())
    );
    assert!(!shell.library().head_render(&key).unwrap().2);
    // The drag ends: one render, then none until the edit changes again.
    shell.values().lock().unwrap().end(drag);
    persist.frame_settled(&mut shell, 20.0);
    assert!(shell.library().head_render(&key).unwrap().2, "stale");
    land(&shell, "v2");
    persist.frame_settled(&mut shell, 21.0);
    assert_eq!(asked(&shell), 0);
    drop((shell, persist));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `photo.history` (docs/design/undo.md, R6): an agent reads a photo's
/// steps once it is closed, from its versions, with the read-only grant
/// every client has: the undone step marked, a page at a time, never by
/// a path.
#[test]
fn an_agent_reads_a_closed_photos_steps_read_only() {
    use helios_gui::shell::photo_history;
    use helios_shell::commands::Origin;
    let dir = scratch("photo-history");
    let path = vault_file(&dir);
    let mut shell = Shell::new(helios_panels(), None);
    let mut persist = Persist::new(
        SqliteStore::open(&path).unwrap(),
        Arc::new(Bus::new()),
        crate::hooks(),
    );
    shell.set_photo_history(photo_history::reader_of(persist.node().clone()));
    let spec = shell
        .specs()
        .into_iter()
        .find(|s| s.id == photo_history::COMMAND)
        .expect("photo.history is declared");
    assert!(spec.read_only, "a read-only client may run it");
    open_exposure(&mut shell, &mut persist, 1);
    let start = shown(&shell);
    set(&shell, start + 1.0, None);
    persist.frame_settled(&mut shell, 10.0);
    // Committed, so the next write is a step of its own (#5258 R7).
    shell.values().lock().unwrap().seal();
    set(&shell, start + 2.0, None);
    persist.frame_settled(&mut shell, 11.0);
    shell.values().lock().unwrap().undo(&Origin::User).unwrap();
    persist.frame_settled(&mut shell, 12.0);
    // The first photo is closed: the second is open.
    open_exposure(&mut shell, &mut persist, 2);
    // The command's handler, as its frame answers it (a run is queued
    // for the frame; this shell draws none).
    let read = shell
        .photo_history(&json!({ "image": id(1).hex() }))
        .unwrap();
    let steps: Vec<(String, bool)> = read["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["label"].as_str().unwrap().to_string(),
                s["undone"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        steps,
        [(format!("set {EV}"), false), (format!("set {EV}"), true)],
        "{read}"
    );
    assert_eq!(
        (read["total"].as_u64(), read["undone"].as_u64()),
        (Some(2), Some(1))
    );
    assert!(read["steps"][0].get("edit").is_none());
    // A page of one, from the first step, with its edit.
    let first = shell
        .photo_history(&json!({ "image": id(1).hex(), "from": 0, "limit": 1, "edits": true }))
        .unwrap();
    assert_eq!(first["steps"].as_array().unwrap().len(), 1);
    assert_eq!(first["more"], true);
    assert!(first["steps"][0]["edit"].is_object(), "{first}");
    // The open photo, never edited: no step.
    let none = shell
        .photo_history(&json!({ "image": id(2).hex() }))
        .unwrap();
    assert_eq!(none["total"], 0);
    // A path is refused: it would say where the photo is.
    assert!(
        shell
            .photo_history(&json!({ "image": "/photos/a.raw" }))
            .is_err()
    );
    drop((shell, persist));
    let _ = std::fs::remove_dir_all(&dir);
}
