//! "Where is your library?" (`shell::library_root`): with no library
//! found, the page opens first, as a focus screen; creating a new library
//! or opening an existing one writes the pointer and asks Helios to start
//! again; "Switch library…" is a command of the Library menu.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use helios_gui::shell::LibraryRootHost;
use helios_gui::shell::library_root::{CHOOSE, SWITCH, WIZARD};
use helios_gui::{Shell, headless, helios_panels};
use helios_shell::commands::Origin;
use serde_json::{Value, json};

fn until(h: &mut Harness<'_, Shell>, what: &str, done: impl Fn(&mut Harness<'_, Shell>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        h.step();
        if done(h) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("never got there: {what}");
}

fn run(h: &mut Harness<'_, Shell>, cmd: &str, args: Value) -> Result<Value, String> {
    let out = h.state_mut().run(cmd, args, Origin::User);
    h.run();
    out
}

/// The page's state, `None` while it is not open.
fn page(h: &mut Harness<'_, Shell>) -> Option<Value> {
    let s = h
        .state_mut()
        .run("admin.wizard.set", json!({ "values": {} }), Origin::User)
        .ok()?;
    (s["id"] == WIZARD || s["wizard"] == WIZARD).then_some(s)
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("helios-where-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A shell with no library, its root keeper in `config`; the restarts
/// asked are counted.
fn shell(config: &std::path::Path, ask: bool) -> (Shell, Arc<AtomicUsize>) {
    let restarts = Arc::new(AtomicUsize::new(0));
    let counted = restarts.clone();
    let mut shell = Shell::new(helios_panels(), None);
    shell.set_first_run(true);
    shell.set_library_root(
        LibraryRootHost {
            config: config.to_path_buf(),
            restart: Arc::new(move || {
                counted.fetch_add(1, Ordering::SeqCst);
            }),
        },
        ask,
    );
    (shell, restarts)
}

fn pointer(config: &std::path::Path) -> Option<String> {
    std::fs::read_to_string(config.join("library-root"))
        .ok()
        .map(|t| t.trim().to_string())
}

/// No library found: the page opens first, its two choices and the
/// folder drawn; "Create a new library" makes the folder, writes the
/// pointer and asks Helios to start again.
#[test]
fn with_no_library_the_page_opens_first_and_create_writes_the_pointer() {
    let base = scratch("create");
    let config = base.join("config");
    let (shell, restarts) = shell(&config, true);
    let mut h = headless::harness(shell, vec2(1280.0, 900.0));
    until(&mut h, "the page opened first", |h| page(h).is_some());
    // The choice (create or open), the folder with its Browse, the room
    // left on its disk, and Continue.
    until(&mut h, "its fields drawn", |h| {
        h.query_all_by_label("Library").next().is_some()
            && h.query_by_label("Browse…").is_some()
            && h.query_by_label_contains("free on this disk").is_some()
            && h.query_by_label("Continue").is_some()
    });
    assert!(h.state().library_root_asked());
    // The suggested place is filled in.
    let s = page(&mut h).unwrap();
    assert_eq!(s["values"]["mode"], "new", "{s}");
    assert!(
        s["values"]["path"]
            .as_str()
            .is_some_and(|p| p.ends_with("Helios Library")),
        "{s}"
    );
    let root = base.join("Pictures").join("Helios Library");
    run(
        &mut h,
        "admin.wizard.set",
        json!({ "key": "path", "value": root.display().to_string() }),
    )
    .unwrap();
    run(&mut h, "admin.wizard.finish", json!({})).unwrap();
    until(&mut h, "the pointer written", |_| {
        pointer(&config).as_deref() == Some(root.display().to_string().as_str())
    });
    assert!(root.is_dir(), "the new library's folder is made");
    assert_eq!(restarts.load(Ordering::SeqCst), 1, "Helios starts again");
    assert!(!h.state().library_root_asked());
    let _ = std::fs::remove_dir_all(&base);
}

/// "Open an existing library": a folder that is not a Helios root is
/// refused, a root is remembered.
#[test]
fn open_checks_the_root_and_writes_the_pointer() {
    let base = scratch("open");
    let config = base.join("config");
    let (shell, restarts) = shell(&config, false);
    let mut h = headless::harness(shell, vec2(1280.0, 900.0));
    let plain = base.join("photos");
    std::fs::create_dir_all(&plain).unwrap();
    // The command's work runs at the next frame: refused, nothing is
    // remembered and Helios does not restart.
    run(
        &mut h,
        CHOOSE,
        json!({ "mode": "open", "path": plain.display().to_string() }),
    )
    .unwrap();
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(pointer(&config), None);
    assert_eq!(restarts.load(Ordering::SeqCst), 0);
    let library = base.join("library");
    std::fs::create_dir_all(&library).unwrap();
    std::fs::write(library.join("library.db"), b"").unwrap();
    run(
        &mut h,
        CHOOSE,
        json!({ "mode": "open", "path": library.display().to_string() }),
    )
    .unwrap();
    until(&mut h, "the pointer written", |_| {
        pointer(&config) == Some(library.display().to_string())
    });
    assert_eq!(restarts.load(Ordering::SeqCst), 1);
    let _ = std::fs::remove_dir_all(&base);
}

/// "Switch library…" is a command of the Library menu, and opens the
/// same page; a library found opens no page on its own.
#[test]
fn switch_library_is_in_the_registry_and_opens_the_page() {
    let base = scratch("switch");
    let (shell, _) = shell(&base.join("config"), false);
    let spec = shell
        .specs()
        .into_iter()
        .find(|c| c.id == SWITCH)
        .expect("Switch library… is registered");
    assert_eq!(spec.title, "Switch library…");
    assert_eq!(spec.category, "Library");
    let mut h = headless::harness(shell, vec2(1280.0, 900.0));
    for _ in 0..10 {
        h.step();
    }
    assert!(page(&mut h).is_none(), "a library found: no page");
    run(&mut h, SWITCH, json!({})).unwrap();
    until(&mut h, "the page opened", |h| page(h).is_some());
    let _ = std::fs::remove_dir_all(&base);
}
