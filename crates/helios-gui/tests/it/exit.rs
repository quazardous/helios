//! Closing: egui-pop's exit runs Helios's `on_exit` (the workspace's
//! layout) before the `app.exit` step, whose default saves the
//! interface's settings, keys and layout.

use std::cell::RefCell;
use std::rc::Rc;

use crate::host::Settle as _;
use egui_pop::model::layout::Layout;
use helios_gui::{Shell, helios_panels};
use helios_shell::commands::Origin;
use serde_json::json;

#[test]
fn exit_runs_on_exit_then_the_exit_step_saves() {
    let dir = std::env::temp_dir().join(format!("helios-exit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let seen: Rc<RefCell<Option<Layout>>> = Rc::default();
    let at_exit = seen.clone();
    let mut shell = Shell::builder(helios_panels(), Some(dir.clone()))
        .on_exit(move |app| *at_exit.borrow_mut() = Some(app.layout()))
        .build();
    shell
        .run("helios.log.detach", json!(null), Origin::User)
        .unwrap();
    shell
        .bind_user_keys("ctrl+shift+e", "vault.reject")
        .unwrap();
    // The queued detach applies at the next frame; a harness draws one.
    let mut h = helios_gui::headless::harness(shell, egui::vec2(800.0, 500.0));
    h.settle();
    h.state_mut().exit().unwrap();
    // The workspace's layout, as the window closed.
    let layout = seen.borrow().clone().expect("on_exit ran");
    assert_eq!(layout.auxiliary[0].panel.as_str(), "helios.log");
    // Then egui-pop's step saved the interface's documents.
    for doc in ["settings", "keymap", "layout"] {
        assert!(dir.join(format!("{doc}.json")).is_file(), "{doc}.json");
    }
    let keymap = std::fs::read_to_string(dir.join("keymap.json")).unwrap();
    assert!(keymap.contains("vault.reject"), "{keymap}");
    // The run is journaled as egui-pop's step.
    let app = h.state().app().handle().clone();
    assert!(
        app.step_traces()
            .iter()
            .any(|t| t.step.as_str() == "app.exit")
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A library with one photo, its vault owned by a local node the shell
/// is attached to, the GUI connected as a client: the desktop at its
/// start.
struct Desktop {
    dir: std::path::PathBuf,
    node: helios_gui::node::LocalNode<helios_vault_sqlite::SqliteStore>,
    client: Option<helios_gui::node::Client>,
    persist: helios_gui::persist::Persist<helios_vault_sqlite::SqliteStore>,
    image: helios_vault::ImageId,
}

fn desktop(name: &str) -> (Desktop, egui_kittest::Harness<'static, Shell>) {
    use helios_gui::node::LocalNode;
    use helios_gui::persist::Persist;
    use helios_vault_sqlite::SqliteStore;

    let dir = std::env::temp_dir().join(format!("helios-quit-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    image::RgbImage::from_fn(8, 6, |x, y| {
        image::Rgb([(x * 30) as u8, (y * 40) as u8, 60])
    })
    .save(dir.join("photo.png"))
    .unwrap();
    let bus = std::sync::Arc::new(helios_core::Bus::new());
    // A long schedule: what reaches the file is the stop's doing.
    let node = LocalNode::open(
        SqliteStore::open(&dir.join("vault.db")).unwrap(),
        bus.clone(),
        std::time::Duration::from_hours(1),
    );
    let client = Some(node.connect());
    // Its layer answers the exports' asks for originals.
    let persist = Persist::with_photo_access(
        node.vault().clone(),
        bus,
        std::sync::Arc::new(egui_pop::api::bus::egui_pop_hooks::Kernel::new()),
        &dir.join("library.helios"),
    );
    let image = persist
        .vault()
        .import_file(&dir.join("photo.png"), 1)
        .unwrap();
    let mut shell = Shell::new(helios_panels(), None);
    shell.attach_node(node.link());
    persist.fill_library(&mut shell).unwrap();
    shell.library_mut().select(0);
    let mut h = helios_gui::headless::harness(shell, egui::vec2(800.0, 500.0));
    h.ctx.set_embed_viewports(false);
    h.settle();
    let d = Desktop {
        dir,
        node,
        client,
        persist,
        image,
    };
    (d, h)
}

impl Desktop {
    /// The GUI ends as the desktop's does: its closing frame sends the
    /// last change, the window's link goes, and the client disconnects
    /// (`on_exit`). Then the node, asked to quit, closes the vault on its
    /// own; the host waits for it. Each step is marked as the desktop's
    /// quit marks it (`helios_gui::quit`); returns how long the quit took.
    fn gui_ends(mut self, mut h: egui_kittest::Harness<'static, Shell>) -> std::time::Duration {
        use helios_gui::quit;
        let started = std::time::Instant::now();
        quit::requested();
        self.persist.frame_settled(h.state_mut(), 10.0);
        quit::mark("vault written (closing frame)");
        h.state_mut().exit().unwrap();
        quit::mark("interface settings, keys and layout saved");
        drop(self.persist);
        quit::mark("vault link dropped");
        drop(h);
        quit::mark("shell dropped");
        let link = self.node.link();
        assert!(link.quitting(), "the shell asked the node to quit");
        assert!(!link.stopped(), "the GUI is still connected");
        drop(self.client.take());
        quit::mark("GUI client disconnected from the node");
        assert!(
            link.wait_stopped(std::time::Duration::from_secs(10)),
            "the node closed the vault"
        );
        assert!(link.flushes() > 0, "flushed as it stopped");
        self.node.stop();
        quit::mark("node stopped");
        let took = started.elapsed();
        let store = helios_vault_sqlite::SqliteStore::open(&self.dir.join("vault.db")).unwrap();
        assert!(!store.report().unclean_shutdown, "closed cleanly");
        let vault = helios_vault::Vault::new(store);
        let row = vault
            .fields_of(&[self.image], &[helios_vault::fields::RATING])
            .unwrap()
            .remove(0);
        assert_eq!(row.get(helios_vault::fields::RATING), Some(&json!(4)));
        drop(vault);
        let _ = std::fs::remove_dir_all(&self.dir);
        took
    }
}

/// The last window closed: Helios quits through the node, which flushes
/// and closes the vault once the GUI is gone; a rating made just before
/// the close is kept.
#[test]
fn closing_the_last_window_closes_the_vault_through_the_node() {
    let (d, mut h) = desktop("last-window");
    h.state_mut()
        .set_last_window(helios_gui::shell::LastWindow::Quit);
    h.state_mut().library_mut().rate(4).unwrap();
    let ctx = h.ctx.clone();
    assert_eq!(
        h.state_mut().main_window_closing(&ctx),
        helios_gui::shell::Closing::Quit
    );
    d.gui_ends(h);
}

/// Quit (the system menu's, File > Quit's command): the same, through the
/// node.
#[test]
fn quitting_closes_the_vault_through_the_node() {
    let (d, mut h) = desktop("quit");
    h.state_mut().library_mut().rate(4).unwrap();
    assert!(!d.node.link().quitting());
    h.state_mut()
        .run("workbench.quit", json!(null), Origin::User)
        .unwrap();
    h.run_steps(2);
    assert!(h.state().quitting());
    d.gui_ends(h);
}

/// A quit with nothing running is quick: the closing frame's last write,
/// the interface saved, the GUI dropped, the node's stop with its last
/// flush and the vault closed, each step marked. The bound: none of these
/// waits on a job or a deadline, so they take milliseconds; 2 s leaves a
/// debug build on a loaded box ample room, and stays under the node's own
/// deadline (`Link::stop_deadline`), past which the black window the
/// owner saw would come back.
#[test]
fn a_quit_with_nothing_running_ends_quickly() {
    let (d, mut h) = desktop("quick");
    h.state_mut().library_mut().rate(4).unwrap();
    h.state_mut()
        .run("workbench.quit", json!(null), Origin::User)
        .unwrap();
    h.run_steps(2);
    assert!(h.state().quitting());
    let took = d.gui_ends(h);
    assert!(
        took < std::time::Duration::from_secs(2),
        "the quit took {took:?}"
    );
}

/// Quit while an export, the node's job, runs: the question comes first;
/// confirmed, the node cancels the export before its last flush, and
/// stops cleanly with what was saved.
#[test]
fn quitting_during_an_export_asks_then_the_node_cancels_it() {
    use egui_kittest::kittest::Queryable as _;
    use helios_gui::export::Exporter;

    let (d, mut h) = desktop("export");
    h.state_mut().library_mut().rate(4).unwrap();
    let link = d.node.link();
    let jobs = h.state().jobs();
    let exporter = Exporter::with_engine(
        d.persist.node().clone(),
        jobs.clone(),
        h.state().export_sink(),
        || {},
        1,
        h.state().viewport().engine().clone(),
    )
    .adopted_by(&link);
    // Held: it is running, nothing written, when Quit comes.
    exporter.pause();
    // Outside the desktop's folder, which its end removes.
    let out = std::env::temp_dir().join(format!("helios-quit-export-out-{}", std::process::id()));
    let kept = helios_gui::export_start::keep(&*h.state().app().handle().bus()).unwrap();
    h.state_mut()
        .run(
            "library.export",
            json!({ "scope": "shown", "format": "png", "folder": out }),
            Origin::User,
        )
        .unwrap();
    h.settle();
    let bundle = h
        .state()
        .workspace_bundle()
        .unwrap_or_else(helios_template::workspace::blank);
    let asks: Vec<_> = kept.take().into_iter().map(|a| a.ask).collect();
    let batch = exporter.run(&bundle, &asks[0]).unwrap();

    h.state_mut()
        .run("workbench.quit", json!(null), Origin::User)
        .unwrap();
    h.run_steps(2);
    assert!(!h.state().quitting(), "asked first");
    assert!(
        h.query_by_label_contains("jobs are running").is_some(),
        "the question about the running export"
    );
    // Its Quit button's command.
    h.state_mut()
        .run("helios.quit.confirmed", json!(null), Origin::User)
        .unwrap();
    h.run_steps(2);
    assert!(h.state().quitting());
    assert_eq!(
        link.running_jobs(),
        std::slice::from_ref(&batch),
        "running until the stop"
    );
    d.gui_ends(h);
    exporter.resume();
    assert!(exporter.wait(std::time::Duration::from_mins(1)));
    assert!(!jobs.cancellable().contains(&batch), "the export ended");
    let written = std::fs::read_dir(&out).map_or(0, Iterator::count);
    assert_eq!(written, 0, "cancelled: nothing written");
    let _ = std::fs::remove_dir_all(&out);
}

/// A local listener of the interface's thread, queued by an emit on
/// another thread while the end splash is up (the shell's own pass no
/// longer drawn): the host's pass runs it (`Shell::run_pending`, called
/// every pass by the main window, splash or not), before the exit.
#[test]
fn a_listener_queued_from_another_thread_runs_without_the_shells_pass() {
    use helios_gui::account_gone::{self, CANCEL_PICKING, Gone, How};
    let shell = Shell::builder(helios_panels(), None).build();
    let bus = shell.app().handle().bus();
    let ran = Rc::new(RefCell::new(Vec::<String>::new()));
    let seen = ran.clone();
    account_gone::listen_local(&*bus, CANCEL_PICKING, move |gone, _| {
        seen.borrow_mut().push(gone.account.clone());
    })
    .unwrap();
    let from = bus.clone();
    std::thread::spawn(move || {
        account_gone::pass(
            &*from,
            Gone {
                account: "a".into(),
                how: How::SignedOut,
            },
        );
    })
    .join()
    .unwrap();
    assert!(ran.borrow().is_empty(), "queued for the interface's thread");
    shell.run_pending();
    assert_eq!(*ran.borrow(), ["a"], "ran on the host's pass");
}
