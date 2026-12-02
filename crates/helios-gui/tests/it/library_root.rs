//! "Where is your library?" (`shell::library_root`): with no library
//! found, the page opens first, as a focus screen; creating a new library
//! or opening an existing one writes the pointer and asks Helios to start
//! again; "Switch library…" is a command of the Library menu. A root
//! whose library has gone gets "Your library is not reachable" instead:
//! Try again, Locate, or Create (said to start empty).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use helios_gui::platform::{
    LibraryOrigin, Resolved, Unreachable, UnreachableLibrary, remember_root, resolve_library_with,
};
use helios_gui::shell::library_root::{CHOOSE, RETRY, SWITCH, UNREACHABLE_WIZARD, WIZARD};
use helios_gui::shell::{LibraryRootHost, RestartOn};
use helios_gui::{Shell, headless, helios_panels};
use helios_shell::commands::Origin;
use serde_json::{Value, json};
use std::sync::Mutex;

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
    page_of(h, WIZARD)
}

/// The state of the wizard `id`, `None` while it is not open.
fn page_of(h: &mut Harness<'_, Shell>, id: &str) -> Option<Value> {
    let s = h
        .state_mut()
        .run("admin.wizard.set", json!({ "values": {} }), Origin::User)
        .ok()?;
    (s["id"] == id || s["wizard"] == id).then_some(s)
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
    let (shell, restarts, _) = shell_with(config, ask);
    (shell, restarts)
}

/// [`shell`], with how each restart was asked.
fn shell_with(
    config: &std::path::Path,
    ask: bool,
) -> (Shell, Arc<AtomicUsize>, Arc<Mutex<Vec<RestartOn>>>) {
    let restarts = Arc::new(AtomicUsize::new(0));
    let how = Arc::new(Mutex::new(Vec::new()));
    let (counted, noted) = (restarts.clone(), how.clone());
    let mut shell = Shell::new(helios_panels(), None);
    shell.set_first_run(true);
    shell.set_library_root(
        LibraryRootHost {
            config: config.to_path_buf(),
            restart: Arc::new(move |on| {
                noted.lock().unwrap().push(on);
                counted.fetch_add(1, Ordering::SeqCst);
            }),
        },
        ask,
    );
    (shell, restarts, how)
}

/// The launch as `main` resolves it (the flag `args`, the pointer in
/// `config`), the shell told when the root cannot be reached.
fn launched(
    config: &std::path::Path,
    args: &[String],
) -> (Shell, Arc<AtomicUsize>, Arc<Mutex<Vec<RestartOn>>>) {
    let resolved = resolve_library_with(args, |_| None, config).unwrap();
    let Resolved::Unreachable(u) = resolved else {
        panic!("not unreachable: {resolved:?}");
    };
    let (mut shell, restarts, how) = shell_with(config, false);
    shell.set_library_unreachable(u);
    (shell, restarts, how)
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
            && h.query_all_by_label_contains("free on this disk")
                .next()
                .is_some()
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

/// The remembered root has gone (its disk unplugged): the launch makes
/// nothing there, and "Your library is not reachable" opens first, its
/// folder, the plain reason, Try again, Locate and Create read through
/// AccessKit. Try again while the folder is still gone does nothing;
/// once it is back with its library, Helios starts again on it, as
/// launched.
#[test]
fn a_gone_library_gets_the_not_reachable_page_and_try_again_restarts_once_back() {
    let base = scratch("gone");
    let config = base.join("config");
    let root = base.join("usb").join("Helios Library");
    remember_root(&config, &root).unwrap();
    let (shell, restarts, how) = launched(&config, &[]);
    assert_eq!(
        shell.library_unreachable(),
        Some(&UnreachableLibrary {
            root: root.clone(),
            origin: LibraryOrigin::Remembered,
            why: Unreachable::Missing,
        })
    );
    let mut h = headless::harness(shell, vec2(1280.0, 900.0));
    until(&mut h, "the page opened first", |h| {
        page_of(h, UNREACHABLE_WIZARD).is_some()
    });
    let folder = root.display().to_string();
    for (what, label) in [
        ("the title", "Your library is not reachable"),
        ("the reason", "was a disk unplugged?"),
        ("Try again", "Try again"),
        ("the other choices", "Or"),
    ] {
        until(&mut h, what, |h| {
            h.query_all_by_label_contains(label).next().is_some()
        });
    }
    // The folder, in the status and in Locate's field.
    until(&mut h, "the folder", |h| {
        h.query_all_by_label_contains(&folder).count() >= 2
    });
    // The other choices, in their list: Locate (picked), Create.
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Or")
        .click();
    until(&mut h, "Locate and Create listed", |h| {
        h.query_by_label("Locate the library…").is_some()
            && h.query_by_label("Create a new library…").is_some()
    });
    h.get_by_label("Locate the library…").click();
    h.run();
    assert!(!root.exists(), "nothing is made in its place");
    // Still gone: Try again leaves the page.
    h.get_by_label("Try again").click();
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(restarts.load(Ordering::SeqCst), 0);
    assert!(!root.exists());
    // Plugged in again: Try again starts Helios on it.
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("library.db"), b"").unwrap();
    h.get_by_label("Try again").click();
    until(&mut h, "Helios starts again", |_| {
        restarts.load(Ordering::SeqCst) == 1
    });
    assert_eq!(*how.lock().unwrap(), vec![RestartOn::Same]);
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(restarts.load(Ordering::SeqCst), 1, "asked once");
    let _ = std::fs::remove_dir_all(&base);
}

/// The page checks on its own: the library back, Helios starts again
/// without a click.
#[test]
fn the_not_reachable_page_retries_on_its_own() {
    let base = scratch("auto");
    let config = base.join("config");
    let root = base.join("nas").join("photos");
    remember_root(&config, &root).unwrap();
    let (shell, restarts, _) = launched(&config, &[]);
    let mut h = headless::harness(shell, vec2(1280.0, 900.0));
    until(&mut h, "the page opened", |h| {
        page_of(h, UNREACHABLE_WIZARD).is_some()
    });
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("library.db"), b"").unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while restarts.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
        h.step();
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(restarts.load(Ordering::SeqCst), 1);
    let _ = std::fs::remove_dir_all(&base);
}

/// Locate: a folder holding a library, checked, rewrites the pointer;
/// Helios starts again on the root remembered (not on the flag it was
/// launched with). A folder that is not a library is refused.
#[test]
fn locate_rewrites_the_pointer() {
    let base = scratch("locate");
    let config = base.join("config");
    let gone = base.join("old").join("Helios Library");
    remember_root(&config, &gone).unwrap();
    let (shell, restarts, how) = launched(&config, &[]);
    let mut h = headless::harness(shell, vec2(1280.0, 900.0));
    until(&mut h, "the page opened", |h| {
        page_of(h, UNREACHABLE_WIZARD).is_some()
    });
    let s = page_of(&mut h, UNREACHABLE_WIZARD).unwrap();
    assert_eq!(s["values"]["mode"], "open", "Locate is offered first: {s}");
    assert_eq!(s["values"]["path"], gone.display().to_string(), "{s}");
    let plain = base.join("photos");
    std::fs::create_dir_all(&plain).unwrap();
    run(
        &mut h,
        CHOOSE,
        json!({ "mode": "open", "path": plain.display().to_string() }),
    )
    .unwrap();
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(restarts.load(Ordering::SeqCst), 0, "not a library: refused");
    let moved = base.join("new-disk").join("Helios Library");
    std::fs::create_dir_all(&moved).unwrap();
    std::fs::write(moved.join("library.db"), b"").unwrap();
    run(
        &mut h,
        "admin.wizard.set",
        json!({ "key": "path", "value": moved.display().to_string() }),
    )
    .unwrap();
    run(&mut h, "admin.wizard.finish", json!({})).unwrap();
    until(&mut h, "the pointer rewritten", |_| {
        pointer(&config) == Some(moved.display().to_string())
    });
    assert_eq!(*how.lock().unwrap(), vec![RestartOn::Remembered]);
    assert!(!gone.exists());
    let _ = std::fs::remove_dir_all(&base);
}

/// Create: the page warns that a new library starts empty, then makes it
/// (here, at the place that had gone: forgotten, so the next launch
/// opens it as new).
#[test]
fn create_warns_then_creates() {
    let base = scratch("recreate");
    let config = base.join("config");
    let root = base.join("mnt").join("photos");
    std::fs::create_dir_all(&root).unwrap();
    remember_root(&config, &root).unwrap();
    helios_gui::platform::record_root(&config, &root).unwrap();
    let (shell, restarts, how) = launched(&config, &[]);
    assert_eq!(
        shell.library_unreachable().map(|u| u.why),
        Some(Unreachable::NoLibrary)
    );
    let mut h = headless::harness(shell, vec2(1280.0, 900.0));
    until(&mut h, "the page opened", |h| {
        page_of(h, UNREACHABLE_WIZARD).is_some()
    });
    until(&mut h, "the reason drawn", |h| {
        // egui-pop's Note exposes its text twice (its Status node and
        // its Label): any match will do.
        h.query_all_by_label_contains("is its disk mounted?")
            .next()
            .is_some()
    });
    assert!(
        h.query_all_by_label_contains("starts empty")
            .next()
            .is_none()
    );
    run(
        &mut h,
        "admin.wizard.set",
        json!({ "key": "mode", "value": "new" }),
    )
    .unwrap();
    until(&mut h, "the warning drawn", |h| {
        h.query_all_by_label_contains("A new library starts empty")
            .next()
            .is_some()
    });
    run(&mut h, "admin.wizard.finish", json!({})).unwrap();
    until(&mut h, "Helios starts again", |_| {
        restarts.load(Ordering::SeqCst) == 1
    });
    assert_eq!(*how.lock().unwrap(), vec![RestartOn::Remembered]);
    assert_eq!(pointer(&config), Some(root.display().to_string()));
    assert!(
        matches!(
            resolve_library_with(&[], |_| None, &config).unwrap(),
            Resolved::Found(_)
        ),
        "the next launch makes the new library there"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// `--library-root` naming a library opened before, now gone, gets the
/// same page: nothing is made there.
#[test]
fn an_explicit_root_with_a_recorded_library_gone_gets_the_page() {
    let base = scratch("flag");
    let config = base.join("config");
    let root = base.join("ext").join("Library");
    helios_gui::platform::record_root(&config, &root).unwrap();
    let args = vec!["--library-root".to_string(), root.display().to_string()];
    let (shell, restarts, _) = launched(&config, &args);
    assert_eq!(
        shell.library_unreachable().map(|u| u.origin),
        Some(LibraryOrigin::Flag)
    );
    let mut h = headless::harness(shell, vec2(1280.0, 900.0));
    until(&mut h, "the page opened", |h| {
        page_of(h, UNREACHABLE_WIZARD).is_some()
    });
    run(&mut h, RETRY, json!({})).unwrap();
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(restarts.load(Ordering::SeqCst), 0);
    assert!(!root.exists());
    let _ = std::fs::remove_dir_all(&base);
}

/// A fresh folder, never recorded, named by the flag (missing or empty):
/// a new library is made there, as before; no page opens.
#[test]
fn a_fresh_explicit_root_still_creates() {
    let base = scratch("fresh");
    let config = base.join("config");
    for root in [base.join("missing"), base.join("empty")] {
        if root.ends_with("empty") {
            std::fs::create_dir_all(&root).unwrap();
        }
        let args = vec!["--library-root".to_string(), root.display().to_string()];
        let found = resolve_library_with(&args, |_| None, &config)
            .unwrap()
            .found()
            .expect("a new library there");
        assert_eq!(found.file, root.join("library.db"));
        assert_eq!(found.origin, LibraryOrigin::Flag);
    }
    let _ = std::fs::remove_dir_all(&base);
}

/// `--library-root` naming a folder of other files, never recorded: no
/// library is made in it. "Where is your library?" opens first on that
/// folder with why (read through AccessKit); finishing on it is refused;
/// an empty folder chosen instead is made into the new library.
#[test]
fn an_explicit_folder_of_other_files_gets_where_is_your_library() {
    let base = scratch("foreign");
    let config = base.join("config");
    let photos = base.join("photos");
    std::fs::create_dir_all(&photos).unwrap();
    std::fs::write(photos.join("a.jpg"), b"").unwrap();
    let args = vec!["--library-root".to_string(), photos.display().to_string()];
    let resolved = resolve_library_with(&args, |_| None, &config).unwrap();
    let Resolved::Foreign { root, origin } = resolved else {
        panic!("not a foreign folder: {resolved:?}");
    };
    assert_eq!(
        (root.as_path(), origin),
        (photos.as_path(), LibraryOrigin::Flag)
    );
    let (mut shell, restarts) = shell(&config, true);
    shell.set_library_foreign(root);
    let mut h = headless::harness(shell, vec2(1280.0, 900.0));
    until(&mut h, "the page opened first", |h| page(h).is_some());
    let s = page(&mut h).unwrap();
    assert_eq!(s["values"]["path"], photos.display().to_string(), "{s}");
    until(&mut h, "the reason under the folder", |h| {
        h.query_all_by_label_contains("This folder holds other files, not a Helios library")
            .next()
            .is_some()
    });
    run(
        &mut h,
        CHOOSE,
        json!({ "mode": "new", "path": photos.display().to_string() }),
    )
    .unwrap();
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(restarts.load(Ordering::SeqCst), 0, "refused");
    assert_eq!(pointer(&config), None);
    assert!(!photos.join("library.db").exists());
    let empty = base.join("Helios Library");
    run(
        &mut h,
        "admin.wizard.set",
        json!({ "key": "path", "value": empty.display().to_string() }),
    )
    .unwrap();
    run(&mut h, "admin.wizard.finish", json!({})).unwrap();
    until(&mut h, "the pointer written", |_| {
        pointer(&config) == Some(empty.display().to_string())
    });
    assert_eq!(restarts.load(Ordering::SeqCst), 1);
    let _ = std::fs::remove_dir_all(&base);
}
