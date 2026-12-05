//! `helios-gui [workspace] [--vault FILE] [--image FILE]`: opens a
//! workspace (a directory, the current one by default) in a window; the
//! vault (`--vault FILE`, else the default library in Helios's data
//! directory, see `platform::library_file`) fills the library with its
//! images, and what the user rates or labels
//! there is written back; with an image, the viewport shows it through an
//! exposure node whose parameters are values (`node/exposure/*`), applied
//! through a mask whose shapes the viewport draws (`node/mask/*`); with
//! both, the image is imported into the vault, opens with its saved edit,
//! and each edit step is saved there as a version.
//! `--snapshot <target> <file.png>` draws it offscreen instead and saves a
//! picture of the target. `--mask-display off|overlay|grey` starts with
//! the mask display in that mode (for pictures and benches).
//! `--node NAME=INSPECT[,CONTROL]` (repeatable) follows a running node's
//! jobs in the jobs centre, Cancel going to its control endpoint; a
//! `tcp://` address takes the node's session token from `--token-file
//! FILE` or `HELIOS_TOKEN` (see `helios_gui::relay`).
//!
//! Helios runs once per user: a later launch hands its files, workspaces
//! and `helios://` links to the running one and exits; `--new-instance`
//! opens a window of its own (see `helios_gui::platform`).

// A window program on Windows, in release: started from Explorer or the
// Start menu, no console opens beside the window. Started from a terminal,
// it writes to that terminal's console (`attach_parent_console`).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use egui_pop::core::focus_mode::SystemFocus;
use egui_pop::model::layout::Layout;
use egui_pop::platform::instance::{self, Instance, Launch, Single};
use helios_core::Message;
use helios_gui::contexts::{self, Opened};
use helios_gui::platform::{self, Open};
use helios_gui::shell::Closing;
use helios_gui::splash::{self, Ending};
use helios_gui::{Shell, headless, helios_panels, helios_panels_with};
use helios_gui::{quit, start};
use helios_node_core::phases;

/// Where a workspace's own files are kept (the profile it uses): in the
/// user's configuration, not in the workspace. Its layout is egui-pop's
/// document (`workspaces/<key>/layout` under the interface's settings).
fn workspace_dir(workspace: &Path) -> PathBuf {
    helios_gui::shell::config_dir()
        .join("workspaces")
        .join(helios_gui::host::workspace_key(workspace))
}

/// A layout an earlier Helios saved beside the workspace's profile, read
/// once when egui-pop has none for the workspace yet.
fn earlier_layout(workspace: &Path, ui_settings: &Path) -> Option<Layout> {
    let key = helios_gui::host::workspace_key(workspace);
    let current = ui_settings.join(format!("workspaces/{key}/layout.json"));
    if current.exists() {
        return None;
    }
    let text = std::fs::read_to_string(workspace_dir(workspace).join("layout.json")).ok()?;
    Layout::from_json(&text).ok()
}

type Persist = helios_gui::persist::Persist<helios_vault_sqlite::SqliteStore>;
type LocalNode = helios_gui::node::LocalNode<helios_vault_sqlite::SqliteStore>;
type Backups = helios_gui::node_jobs::Backups<helios_vault_sqlite::SqliteStore>;
/// The node's library, as the desktop wires it.
type Library = helios_node_core::desktop::Library<helios_vault_sqlite::SqliteStore>;

/// A problem worth knowing: on the terminal, and in the log file (set up
/// right after the instance check).
fn warn(text: &str) {
    eprintln!("helios-gui: {text}");
    log::warn!(target: "helios", "{text}");
}

/// The library being read on a thread of its own as the window opens.
type LibraryReading = std::sync::mpsc::Receiver<Result<helios_gui::persist::LibraryRows, String>>;

/// Starts reading the library through the node on a thread of its own.
fn read_library(reader: helios_gui::persist::Reader) -> LibraryReading {
    let (tx, reading) = std::sync::mpsc::channel();
    let sender = tx.clone();
    let step = phases::boot().begin(Message::new("gui-boot-library-read", "Reading the library"));
    let spawned = std::thread::Builder::new()
        .name("helios-library-read".into())
        .spawn(move || {
            let _step = step;
            // In the default sort: a workspace sorted otherwise reads it
            // again once shown.
            let rows =
                helios_gui::persist::read_library(&reader, helios_gui::library::DEFAULT_SORT);
            if let Ok(rows) = &rows {
                start::mark(&format!("library read ({} images, its thread)", rows.len()));
            }
            let _ = sender.send(rows);
        });
    if let Err(e) = spawned {
        let _ = tx.send(Err(format!("no thread to read the library: {e}")));
    }
    reading
}

/// Shows the library read (on a thread of its own at the start), and reads
/// the thumbnails behind it.
fn show_library(
    shell: &mut Shell,
    persist: &Persist,
    rows: helios_gui::persist::LibraryRows,
) -> Result<(), String> {
    let files = persist.show_library(shell, rows)?;
    show_thumbnails(shell, persist, &files);
    Ok(())
}

/// Reads the thumbnails behind the library shown: from the thumbnail
/// cache, else asked of the node's photo-access layer (wherever the
/// photo's copy is: a disk here, a card, another node).
fn show_thumbnails(shell: &mut Shell, persist: &Persist, files: &[(String, std::path::PathBuf)]) {
    // Quick open opens them from there.
    shell.set_image_files(files.iter().cloned());
    // A new pool replaces the last (an import filled the library again):
    // the thumbnails already shown are not read again.
    let cache = THUMB_CACHE.get().cloned().flatten();
    let source = Arc::new(helios_gui::thumbnails::LayerSource::of_node(
        persist.node().clone(),
        cache.as_deref(),
    ));
    let loader = helios_gui::thumbnails::start(shell, cache, source);
    // The grid says what it shows: the layer fetches those first.
    helios_gui::thumbnails::publish_visible(
        shell,
        &loader,
        helios_gui::thumbnails::declare_to(persist.node().clone()),
    );
    *THUMB_LOADER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(loader);
}

/// Reads again the thumbnails of the photos `ids`, fetched from other
/// nodes since their cells were drawn (their placeholder shown).
fn thumbnails_arrived(shell: &mut Shell, ids: &[String]) {
    let loader = THUMB_LOADER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(loader) = loader.as_ref() {
        helios_gui::thumbnails::arrived(shell, loader, ids);
    }
}

/// The thumbnail cache of the library opened (none without a vault, or
/// when its folder cannot be made).
static THUMB_CACHE: std::sync::OnceLock<Option<Arc<helios_thumbs::ThumbCache>>> =
    std::sync::OnceLock::new();

/// The pool filling the library's thumbnails.
static THUMB_LOADER: std::sync::Mutex<Option<helios_gui::thumbnails::Loader>> =
    std::sync::Mutex::new(None);

/// The time in seconds since the epoch, as the vault's link counts it.
fn seconds_f64() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// The health check's runner on `bus`: Helios's checks, each module's over what
/// it reads (the volumes mounted, the vault and its file, its backups),
/// with what the desktop hands them: the cards an import left short, still inserted, the
/// `health.destinationDays` setting read from `settings`, the GPU in use
/// and its kernels, the plugins installed, each probed, and the
/// catalogue's snapshots; the ignored findings kept beside Helios's
/// settings. The plugins' own checks join them, owned by each plugin, a
/// connector's handed its accounts by `accounts`.
fn health_runner(
    bus: Arc<dyn egui_pop::api::bus::bus_contract::Bus>,
    library: Option<Library>,
    file: Option<PathBuf>,
    cards: helios_gui::backup_end::CardList,
    settings: egui_pop::core::binding::SharedStore,
    plugins: Arc<helios_plugin::Broker>,
    accounts: Option<&helios_plugin::health::AccountsFn>,
) -> helios_health::runner::Runner {
    use helios_health::{Findings, Ignored, runner};
    use helios_storage::health::backup::CardShort;
    // Whether a connector has an account: a source plugin no account
    // uses yet waits for its permissions without anything to warn of.
    let book = library.as_ref().map(Library::accounts);
    let inputs = match library {
        Some(library) => library.health_inputs(helios_storage::system(), file),
        None => helios_node_core::health::HealthInputs::new(helios_storage::system(), None, file),
    };
    let gpu = helios_health::Gather::new(|_| helios_gpu::health::gpu());
    let desktop = helios_gui::shell::HealthDesktop {
        destination_days: Box::new(move || helios_gui::platform::destination_days(&settings)),
        // The one card list: the cards inserted still short.
        cards: Box::new(move || {
            cards
                .waiting()
                .into_iter()
                .map(|c| CardShort {
                    label: c.label,
                    short: c.short,
                })
                .collect()
        }),
        gpu: gpu.clone(),
        plugins: helios_health::Gather::new({
            let plugins = plugins.clone();
            move |_| helios_plugin::health::installed::probe(&plugins, book.as_deref())
        }),
        snapshots: Some(Box::new(helios_gui::catalogue::health)),
    };
    let ignored = Ignored::load(&helios_gui::shell::config_dir().join("health-ignored.json"));
    let mut registry = helios_gui::shell::health_checks(bus, &inputs, desktop);
    helios_health::add_owned(
        &mut registry,
        helios_gpu::health::OWNER,
        vec![helios_health::over(
            helios_gpu::health::Kernels::new(health_kernels()),
            &gpu,
        )],
    );
    helios_plugin::health::register(&mut registry, &plugins, accounts);
    runner::Runner::new(
        registry,
        helios_health::Context::default,
        Findings::with_ignored(ignored),
        runner::Schedule::desktop(std::time::Instant::now()),
    )
}

/// Compiles every GPU kernel of the modules Helios links on the device
/// open (none without one); run by the health check's thread.
fn health_kernels() -> impl Fn() -> Vec<helios_gpu::health::Kernel> + Send + Sync + 'static {
    let catalogue = helios_gui::templates::modules();
    let kernels: Vec<(String, helios_core::GpuKernel)> = catalogue
        .module_names()
        .filter_map(|n| Some((n.to_string(), catalogue.get_module(n)?.gpu_kernel()?)))
        .collect();
    move || {
        let Some((_, gpu)) = helios_gpu::shared::opened() else {
            return Vec::new();
        };
        kernels
            .iter()
            .map(|(module, kernel)| helios_gpu::health::Kernel {
                module: module.clone(),
                error: gpu.compile(module, *kernel).err(),
            })
            .collect()
    }
}

/// A connector's accounts as its plugin's health check is handed them:
/// each with its id, its name as shown, its state and an access token
/// (renewed if need be; null when there is none to give, the account
/// then needing a reconnection).
fn health_accounts_of(
    book: Arc<dyn helios_connect::account::AccountBook>,
    secrets: Arc<dyn helios_connect::account::Secrets>,
    web: Arc<dyn helios_connect::connect::WebSteps>,
) -> helios_plugin::health::AccountsFn {
    use helios_connect::account::AccountState;
    Arc::new(move |connector: &str| {
        let accounts = book.accounts().unwrap_or_else(|e| {
            log::warn!("health: accounts: {e}");
            Vec::new()
        });
        accounts
            .into_iter()
            .filter(|a| a.connector == connector)
            .map(|a| {
                let auth = match a.state {
                    AccountState::Connected => web
                        .access_token(book.as_ref(), secrets.as_ref(), &a.id)
                        .inspect_err(|e| log::warn!("health: account {}: {e}", a.id))
                        .ok(),
                    _ => None,
                };
                serde_json::json!({
                    "id": a.id,
                    "label": a.shown(),
                    "state": a.state.name(),
                    "auth": auth,
                })
            })
            .collect()
    })
}

/// Fills, on a thread of its own, the capture fields (time, camera, lens,
/// settings) of the photos imported before Helios kept them
/// (`helios_library::capture::backfill`): a job in the jobs centre that
/// resumes where the last one stopped, and does nothing once finished;
/// then, the same way, the culling signals (`helios_library::cull`).
fn backfill_captures(library: Library, jobs: helios_core::jobs::Jobs) {
    std::thread::spawn(move || library.backfill(&jobs, |e| warn(&e)));
}

/// The library's folder, kept in its vault: where chosen photos are
/// copied when the import window's Into names none.
struct LibraryFolder(Library);

impl helios_gui::shell::LibraryFolder for LibraryFolder {
    fn get(&self) -> Result<Option<PathBuf>, String> {
        self.0.folder()
    }

    fn set(&self, dir: &Path) -> Result<(), String> {
        let dir = std::path::absolute(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        self.0.set_folder(&dir)
    }

    fn has_camera_looks(&self) -> bool {
        self.0.has_camera_looks()
    }
}

fn seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Set by a catalogue restore or a reset: Helios starts again once its
/// window has closed and its vault is released. Cleared when that quit
/// is abandoned (`Shell::on_quit_abandoned`): a later, ordinary quit
/// never restarts.
static RESTART: AtomicBool = AtomicBool::new(false);

/// Set on the Helios a restart starts ([`RESTART`]): the one quitting
/// still holds the single-instance socket for a moment, and a launch that
/// found it would hand over to it and exit, leaving no Helios at all.
const RESTARTED: &str = "HELIOS_RESTARTED";

/// How long a restarted Helios waits for the one before it to quit.
const RESTART_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// Set with [`RESTART`] when the person chose a library root: Helios
/// starts again on the root remembered, without the `--library-root`,
/// `--vault` or `HELIOS_LIBRARY_ROOT` it was launched with.
static RESTART_ON_REMEMBERED: AtomicBool = AtomicBool::new(false);

/// A reset the person confirmed (Settings > Danger zone): run once the
/// window has closed and the library is released, before Helios starts
/// again on its first-run setup (`helios_gui::reset`). Dropped when the
/// quit it was confirmed for is abandoned.
static PENDING_RESET: std::sync::LazyLock<helios_gui::reset::Pending> =
    std::sync::LazyLock::new(helios_gui::reset::Pending::default);

/// The reset's commands (`helios_gui::reset`): the photo folders read
/// through the node (`library.folders`) and the library's folder, the
/// plan confirmed kept for the end, then Helios asked to quit.
fn reset_commands(
    shell: &mut Shell,
    persist: Option<&Persist>,
    library: Option<Library>,
    file: Option<PathBuf>,
    ctx: &egui::Context,
) -> Result<(), String> {
    use helios_gui::reset;
    let places = reset::places(file).ok_or("Helios's folders cannot be told here")?;
    let node = persist.map(|p| p.node().clone());
    let photos = move || {
        let folders = node
            .as_ref()
            .and_then(|n| {
                n.call("library.folders", serde_json::json!({}))
                    .wait_timeout(std::time::Duration::from_secs(10))
            })
            .and_then(Result::ok)
            .unwrap_or_default();
        let folder = library.as_ref().and_then(|l| l.folder().ok().flatten());
        reset::photos_of(&folders, folder)
    };
    let egui = ctx.clone();
    let go = move || {
        RESTART.store(true, Ordering::Relaxed);
        QUIT_ASKED.store(true, Ordering::SeqCst);
        egui.request_repaint();
        Ok(())
    };
    // The quit abandoned: no restart at a later quit (the plan itself is
    // dropped by `reset::register`'s own hook).
    shell.on_quit_abandoned(|| {
        RESTART.store(false, Ordering::Relaxed);
        None
    });
    // "Forget accounts": the system keyring's Helios entries.
    helios_gui::forget::register(shell, Arc::new(helios_gui::forget::SystemKeyring))?;
    // A reset of everything recorded the photo folders: the first-run
    // setup offers to add them back where they are.
    shell.offer_reimport(helios_node_core::reset::pending_reimport(&places.data));
    reset::register(
        shell,
        reset::Reset {
            places,
            photos: Arc::new(photos),
            pending: PENDING_RESET.clone(),
            go: Arc::new(go),
        },
    )
}

/// The person chose "Quit now" on the end splash: the node's stop is left.
static QUIT_NOW: AtomicBool = AtomicBool::new(false);

/// The end splash saw the end's steps done (or left): eframe's return is
/// waited for a short grace only.
static ENDED: AtomicBool = AtomicBool::new(false);

/// The window's context, once it is open: a request to end from the
/// system (`helios_gui::ending`) closes it as Ctrl+Q does.
static WINDOW: std::sync::OnceLock<egui::Context> = std::sync::OnceLock::new();

/// The system asked Helios to end (`helios_gui::ending`): the main
/// window's close quits whatever windows are open, without a question.
static SESSION_ENDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Helios was asked to quit from outside the main window's pass (the
/// system's end of session, a catalogue restore): the pass runs Quit
/// (`workbench.quit`), which ends in egui-pop's `quit`, the main window's
/// `window.close` on the bus; no raw viewport close.
static QUIT_ASKED: AtomicBool = AtomicBool::new(false);

/// SIGTERM, SIGINT and SIGHUP (on Windows, the console's events and the
/// session's end) close Helios as Ctrl+Q does; ended before the window
/// opens or past the deadline, the session is marked clean only if the
/// library is closed (or there is none), else left marked as not ended
/// cleanly ([`helios_gui::ending::Ending::mark_session`]).
fn listen_for_ending() -> Arc<helios_gui::ending::Ending> {
    use helios_gui::ending::{DEADLINE, Ending};
    let ending = Ending::new(
        Box::new(|| {
            let Some(ctx) = WINDOW.get() else {
                return false;
            };
            SESSION_ENDING.store(true, std::sync::atomic::Ordering::SeqCst);
            QUIT_ASKED.store(true, Ordering::SeqCst);
            ctx.request_repaint();
            true
        }),
        Box::new(|code| std::process::exit(code)),
        DEADLINE,
        platform::crash_dir(),
    );
    if let Err(e) = helios_gui::ending::listen(ending.clone()) {
        warn(&format!("the system's requests to end are not heard: {e}"));
    }
    ending
}

/// Catalogue snapshots (`helios_gui::catalogue`): one taken by hand
/// (copied to the backup disks on a thread of its own), the list, and a
/// restore (asked of the vault, then Helios closes and starts again).
/// Then the schedule: a thread looks every ten minutes whether the
/// newest snapshot is older than `catalogue.snapshotEvery`.
fn catalogue_commands(
    shell: &mut Shell,
    persist: &Persist,
    file: PathBuf,
    ctx: &egui::Context,
) -> Result<(), String> {
    use helios_gui::catalogue;
    use helios_shell::commands::CommandSpec;
    use serde_json::{Value, json};

    let settings = shell.app().handle().store();
    let (node, at, store) = (persist.node().clone(), file.clone(), settings.clone());
    // Each snapshot is a job: the node's promise of it shows in Activity.
    let jobs = shell.jobs();
    let by_hand = jobs.clone();
    shell.register(
        CommandSpec::new(
            catalogue::SNAPSHOT_COMMAND,
            "Snapshot the catalogue now: a verified copy next to it, then copied to the backup disks plugged in",
            "Library",
        ),
        move |_, _| {
            // Taken off the frame: the copy waits for a writer holding
            // the catalogue.
            catalogue::take_by_hand(Some(by_hand.clone()), &node, &at, catalogue::keep(&store), |taken| {
                if let Err(e) = taken {
                    warn(&format!("catalogue snapshot: {e}"));
                }
            })?;
            Ok(json!({ "taking": true, "folder": helios_vault_sqlite::snapshot::dir(&at) }))
        },
    )?;
    let (at, t) = (file.clone(), shell.texts());
    shell.register(
        CommandSpec::new(
            catalogue::LIST_COMMAND,
            "The catalogue's snapshots, next to it and on the backup disks plugged in, newest first, each with how old it is and where",
            "Library",
        )
        .read_only(),
        move |_, _| {
            let mounted = helios_storage::system().volumes();
            serde_json::to_value(catalogue::list(&at, &mounted))
                .map(|list| helios_gui::shell::snapshot_rows(&t, list))
                .map_err(|e| e.to_string())
        },
    )?;
    // The restore lives for the quit it asked: that quit abandoned, the
    // request is dropped, so a later launch does not replace the
    // catalogue the person went on working in.
    let at = file.clone();
    shell.on_quit_abandoned(move || {
        RESTART.store(false, Ordering::Relaxed);
        let marker = helios_node_core::catalogue::pending_file(&at);
        if !marker.exists() {
            return None;
        }
        if let Err(e) = std::fs::remove_file(&marker) {
            warn(&format!("catalogue restore: {}: {e}", marker.display()));
            return None;
        }
        warn("catalogue restore dropped: Helios did not quit, the catalogue stays");
        Some(Message::new(
            "gui-catalogue-restore-dropped",
            "Catalogue restore cancelled: Helios did not quit, so the catalogue was not replaced. Ask for the restore again.",
        ))
    });
    let (at, egui) = (file.clone(), ctx.clone());
    shell.register(
        CommandSpec::new(
            catalogue::RESTORE_COMMAND,
            "Restore the catalogue's library-wide data from a snapshot (`file`): Helios closes and starts again, this computer's own data kept and the catalogue as it was kept aside",
            "Library",
        ),
        move |args, _| {
            let from = args
                .get("file")
                .or_else(|| args.get("snapshot"))
                .and_then(Value::as_str)
                .ok_or("`file` is missing")?;
            helios_node_core::catalogue::request_restore(&at, Path::new(from))?;
            RESTART.store(true, Ordering::Relaxed);
            QUIT_ASKED.store(true, Ordering::SeqCst);
            egui.request_repaint();
            Ok(json!({ "restarting": true }))
        },
    )?;
    // The schedule. The thread holds the node's client only while it
    // works, so quitting releases it.
    let node = Arc::downgrade(persist.node());
    std::thread::Builder::new()
        .name("catalogue-snapshots".into())
        .spawn(move || {
            std::thread::sleep(std::time::Duration::from_mins(2));
            loop {
                let Some(node) = node.upgrade() else { return };
                if helios_vault_sqlite::snapshot::due(&file, catalogue::every(&settings), seconds())
                {
                    let mounted = helios_storage::system().volumes();
                    if let Err(e) = catalogue::take_reported(
                        Some(&jobs),
                        &node,
                        &mounted,
                        &file,
                        "daily",
                        catalogue::keep(&settings),
                    ) {
                        warn(&format!("catalogue snapshot: {e}"));
                    }
                }
                drop(node);
                std::thread::sleep(std::time::Duration::from_mins(10));
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// The library operations as commands (see `helios_library`): an import
/// runs as a job on the shell's jobs (`helios.job.*`, in the jobs centre, where
/// it is cancelled), the library filled again when it ends, its
/// duplicates listed in the Duplicates panel, its photos' darktable edits
/// kept as versions (unless `darktable` is false), the darktable edits
/// not kept whole in the Log panel and its end said; stack suggestions are
/// recorded, and applied once accepted (the Stacks panel answers them).
fn library_commands(
    shell: &mut Shell,
    persist: &Persist,
    import_watch: Option<&helios_node_core::import_promise::Watch>,
    backups: Option<&Arc<Backups>>,
    plugins: &Arc<helios_plugin::Broker>,
    ctx: &egui::Context,
) -> Result<(), String> {
    use helios_library::stacks;
    use helios_shell::commands::CommandSpec;
    use serde_json::{Value, json};

    let text = |args: &Value, key: &str| args.get(key).and_then(Value::as_str).map(String::from);
    let (library, jobs) = (persist.library().clone(), shell.jobs());
    // The node's backups, for the strategy's "after each import".
    let after_import = backups.cloned();
    let ctx = ctx.clone();
    // Each file's line goes to the shell with the import's arguments (the
    // Duplicates panel, so a duplicate kept is imported again the same
    // way; the Log panel), then the import's end.
    let lines = shell.import_sink();
    // Every import's end, whichever path ran it, is said once
    // (`helios_gui::import_end`): the cameras' default looks put on its
    // raws first, then the listeners of `import.ended` in their order.
    {
        let library = library.clone();
        shell.set_import_ends(
            Some(Arc::new(move |changes| {
                library
                    .camera_looks_on_import(changes, seconds())
                    .map_err(|m| m.english)
            })),
            ctx.clone(),
        );
    }
    let ends = shell.import_ends();
    {
        // The strategy's "after each import", run by the node.
        let backed = after_import.clone();
        shell.listen_import_ended_by(helios_gui::import_end::BACKUPS, move |end| {
            if let (Some(backups), Ok(report)) = (&backed, &end.outcome) {
                backups.start(
                    helios_storage::strategy::Trigger::OnImport,
                    Some(report.clone()),
                );
            }
        })?;
        // The Library filled again: `library.changed`, with what the
        // vault said meanwhile (`helios_gui::library_changed`).
        persist.listen_import_refill(shell)?;
    }
    // Each import that changed the library is one undo step of its own
    // scope; undo and redo move the vault's rows, never a file, then the
    // Library is filled again.
    // Walked by the node (`library.changes.apply`): the step's rows all
    // moved or none; then the library said changed.
    shell.library_history().set_apply(persist.history_apply());
    // The source plugins (`import.source`): their accounts in the import
    // window, the photos chosen in a service's page imported by the
    // window's Import as fetched copies.
    for provider in helios_plugin::source::providers(plugins) {
        shell.add_import_connector(Arc::new(provider));
    }
    // Accounts saved twice on one identity, for the connectors that take
    // one source per account: merged once, their imports kept.
    {
        let library = library.clone();
        shell.merge_duplicate_accounts(&move |from, to| library.merge_sources(from, to));
    }
    {
        let (library, jobs) = (library.clone(), jobs.clone());
        shell.set_import_remote(Arc::new(move |job, mut emit| {
            let mut options = helios_gui::importers::options(&job.args)?;
            // A pick is the person's, in the import window, unless the
            // job's arguments say who asked.
            if options.origin.is_none() {
                options.origin = Some("user".into());
            }
            // The window asks for Into before the service's page opens
            // when there is no library folder; should it be gone since,
            // say so in the desktop's words, not the command line's.
            let into = matches!(
                &options.placement,
                helios_library::import::Placement::Copy { into: Some(_) }
            );
            if !into && library.folder()?.is_none() {
                return Err("no folder to copy the photos into: set Into in the Choices".into());
            }
            let remote = helios_library::fetch::Remote {
                connector: job.connector.as_ref(),
                source: job.source,
                items: job.items,
                new_only: false,
                holder: None,
                clock: None,
            };
            // Its end is said by the window, once for all its batches.
            library.import_remote(&jobs, &remote, &options, seconds(), &mut emit)
        }));
    }
    {
        // Which chosen photos the Library holds already: marked in the
        // import window's grid.
        let library = library.clone();
        shell.set_import_remote_known(Arc::new(move |source, items| {
            library.in_library(source, items).unwrap_or_else(|e| {
                warn(&format!("chosen photos in the Library: {e}"));
                vec![false; items.len()]
            })
        }));
    }
    shell.set_import_library_folder(Arc::new(LibraryFolder(library.clone())));
    // The person's imports run as the node's promises: the desktop hears
    // each, for its undo step, its panels and the backups after it, and
    // follows the promises in its status bar.
    if let Some(watch) = import_watch {
        let heard: Arc<dyn helios_node_core::import_promise::ImportWatch> = Arc::new(
            helios_gui::import_end::NodeWatch::new(lines.clone(), ends.clone()),
        );
        *watch
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(heard);
        shell.follow_activity(persist.node().clone());
    }
    // The first-run setup opens when a required step is not done.
    shell.set_first_run(true);
    let plugins = plugins.clone();
    shell.register(
        CommandSpec::new(
            helios_gui::shell::IMPORT_COMMAND,
            "Import a folder or a card (`path`, or `paths` for several files and folders; `importer`: `plugin`, `importer` and `source` to import through an importer plugin; `copy`, `into`, `rename`, `layout`, `duplicates`; `darktable`: false leaves the .xmp sidecars out; `camera_look`: false leaves the cameras' default looks off the raws)",
            "Library",
        ),
        move |args, origin| {
            // Who asked, for the import history: the window's imports say
            // it in their arguments, being run later as the user.
            let mut args = args.clone();
            if args.get("origin").is_none() {
                args["origin"] = json!(helios_gui::persist::who(origin));
            }
            let args = &args;
            let options = helios_gui::importers::options(args)?;
            let through = args.get("importer").is_some().then(|| plugins.clone());
            let mut sources: Vec<std::path::PathBuf> = args
                .get("paths")
                .and_then(Value::as_array)
                .map(|p| p.iter().filter_map(Value::as_str).map(Into::into).collect())
                .unwrap_or_default();
            sources.extend(text(args, "path").map(Into::into));
            if sources.is_empty() && through.is_none() {
                return Err("`path` is missing".into());
            }
            let (library, jobs, ends) = (library.clone(), jobs.clone(), ends.clone());
            let (lines, asked) = (lines.clone(), args.clone());
            std::thread::spawn(move || {
                // The job's events say how it went; the lines feed the
                // Duplicates panel.
                let mut emit = |line: &Value| {
                    let _ = lines.send((asked.clone(), line.clone()));
                };
                let ended = match &through {
                    // The plugin lists, Helios imports.
                    Some(plugins) => {
                        let import = |files: &[std::path::PathBuf], options: &_, emit: &mut _| {
                            library.import(&jobs, files, options, seconds(), emit)
                        };
                        helios_gui::importers::run(plugins, &jobs, &asked, &mut emit, import)
                    }
                    None => library.import(&jobs, &sources, &options, seconds(), &mut emit),
                };
                // The cameras' default looks (the import window's "Apply
                // the camera's default look", on unless `camera_look` is
                // false) and the rest of its end: `import.ended`.
                match ended {
                    Ok(report) => ends.ended(&asked, report, None),
                    Err(e) => ends.failed(&asked, &e),
                }
            });
            Ok(json!({ "queued": true }))
        },
    )?;
    // "Back up now": the node runs the copies.
    if let Some(backups) = backups {
        helios_gui::node_jobs::register_back_up_now(shell, backups)?;
    }
    let changed = persist.library().clone();
    shell.register(
        CommandSpec::new(
            helios_library::health::ACKNOWLEDGE_CHANGED,
            "Acknowledge the photos changed outside Helios: clears their mark (`images`: ids, every photo when absent); their new content stays recorded",
            "Library",
        ),
        move |args, _| {
            let images = args
                .get("images")
                .and_then(Value::as_array)
                .map(|ids| {
                    ids.iter()
                        .map(|i| helios_vault::ImageId::from_hex(i.as_str().unwrap_or("")))
                        .collect::<Result<Vec<_>, _>>()
                })
                .transpose()?
                .unwrap_or_default();
            let cleared = changed.acknowledge_changed(&images)?;
            Ok(json!({ "cleared": cleared }))
        },
    )?;
    // The stacks' commands run on the desktop's node, as whoever ran
    // them; the answer is the node's, without its envelope.
    let node = persist.node().clone();
    shell.register(
        CommandSpec::new(
            "library.stacks.suggest",
            "Suggest stacks (`images`: ids, every image when absent; `resolver`)",
            "Library",
        ),
        move |args, origin| {
            let images = args.get("images").cloned().unwrap_or_else(|| json!([]));
            let resolver = text(args, "resolver").unwrap_or_else(|| stacks::RULES.into());
            on_node(
                &node,
                "library.stacks.suggest",
                json!({ "images": images, "resolver": resolver }),
                origin,
                "decision",
            )
        },
    )?;
    let node = persist.node().clone();
    shell.register(
        CommandSpec::new(
            "library.stacks.accept",
            "Accept a stack suggestion (`decision`; `groups`: the ones taken, all when absent)",
            "Library",
        ),
        move |args, origin| {
            let id = text(args, "decision").ok_or("`decision` is missing")?;
            let groups: Option<Vec<u64>> = args
                .get("groups")
                .and_then(Value::as_array)
                .map(|g| g.iter().filter_map(Value::as_u64).collect());
            on_node(
                &node,
                "library.stacks.accept",
                json!({ "decision": id, "groups": groups }),
                origin,
                "decision",
            )
        },
    )?;
    let node = persist.node().clone();
    shell.register(
        CommandSpec::new(
            "library.stacks.decline",
            "Decline a stack suggestion (`decision`)",
            "Library",
        ),
        move |args, origin| {
            let id = text(args, "decision").ok_or("`decision` is missing")?;
            on_node(
                &node,
                "library.stacks.decline",
                json!({ "decision": id }),
                origin,
                "decision",
            )
        },
    )?;
    // The image map: forget a folder or a volume (its sightings not in
    // the Library go; listings skip it until listed again on purpose).
    let map = persist.library().clone();
    shell.register(
        CommandSpec::new(
            helios_gui::shell::FORGET_FOLDER,
            "Forget a folder in the image map (`path`): its files not in the Library",
            "Library",
        ),
        move |args, _| {
            let path = text(args, "path").ok_or("`path` is missing")?;
            map.forget_folder(
                helios_storage::system().volumes(),
                Path::new(&path),
                seconds(),
            )
            .map(|n| serde_json::json!({ "forgotten": n }))
        },
    )?;
    let map = persist.library().clone();
    shell.register(
        CommandSpec::new(
            helios_gui::shell::FORGET_VOLUME,
            "Forget a volume in the image map (`volume`, its id): its files not in the Library",
            "Library",
        ),
        move |args, _| {
            let id = text(args, "volume").ok_or("`volume` is missing")?;
            map.forget_volume(&id, seconds())
                .map(|n| serde_json::json!({ "forgotten": n }))
        },
    )?;
    let node = persist.node().clone();
    shell.register(
        CommandSpec::new("library.stacks.list", "List the stacks", "Library"),
        move |_, origin| on_node(&node, "library.stacks.list", json!({}), origin, "stacks"),
    )?;
    let node = persist.node().clone();
    shell.register(
        CommandSpec::new(
            "library.stacks.dissolve",
            "Dissolve a stack, keeping its images (`stack`)",
            "Library",
        ),
        move |args, origin| {
            let id = text(args, "stack").ok_or("`stack` is missing")?;
            on_node(
                &node,
                "library.stacks.dissolve",
                json!({ "stack": id }),
                origin,
                "stack",
            )
        },
    )?;
    Ok(())
}

/// How long a command run on the desktop's node is waited for.
const NODE_ANSWER: std::time::Duration = std::time::Duration::from_mins(1);

/// Runs `method` on the desktop's node as `origin` ran it, waiting for
/// the node, and returns the answer's `key`.
fn on_node(
    node: &helios_inspect::client::Client,
    method: &str,
    params: serde_json::Value,
    origin: &helios_shell::commands::Origin,
    key: &str,
) -> Result<serde_json::Value, String> {
    let who = helios_gui::persist::who(origin);
    let pending = node.call_with(
        method,
        params,
        helios_inspect::client::CallMeta::origin(&who),
    );
    match pending.wait_timeout(NODE_ANSWER) {
        Some(Ok(mut answer)) => Ok(answer[key].take()),
        Some(Err(e)) => Err(e.message),
        None => Err(format!("the node did not answer `{method}`")),
    }
}

/// A file through the workspace's network (its template's, as edited;
/// an exposure through a mask for a workspace not made from one): the
/// network and the node the viewport shows. A raw's sensor data when the
/// network reads a raw, else a picture or a raw's embedded preview.
fn image_graph(
    path: &Path,
    bundle: &helios_template::Bundle,
) -> Result<(helios_core::Graph, helios_core::NodeId), String> {
    helios_gui::templates::open_file(path, bundle)
}

/// What the viewport shows, to open again when the workspace's network
/// changes.
enum Shown {
    /// An image of the library, by id.
    Library(String),
    /// A file opened on its own.
    File(PathBuf),
}

/// An image made ready on a thread of its own: decoded through the
/// workspace's network and, with a vault, imported there.
struct Prepared {
    path: PathBuf,
    image: Option<helios_vault::ImageId>,
    graph: helios_core::Graph,
    node: helios_core::NodeId,
}

/// How long an open holds the router's background work back at most.
const OPEN_HOLD: std::time::Duration = std::time::Duration::from_secs(15);

/// What a thread making an image ready sends.
enum Ready {
    /// A raw's embedded preview, alone in its graph: the first paint
    /// while the raw is developed.
    First(helios_core::Graph, helios_core::NodeId),
    /// The image through the workspace's network, or why it is not.
    Done(Result<Prepared, String>),
}

/// An image being made ready off the window's thread: the window opens it
/// in the first frame after it is (decoding a raw's preview takes long
/// enough to hold the window up).
struct Preparing {
    path: PathBuf,
    /// The library's image, by id, when it was opened from there.
    library: Option<String>,
    ready: std::sync::mpsc::Receiver<Ready>,
}

/// Starts making an image of the library ready, off the window's thread:
/// a raw's embedded preview first, then the image through `bundle`'s
/// network (the darkroom applies its head version's edit), the `decoded`
/// state of `states` (a warm-up may have computed it, or be computing it).
fn prepare_library(
    id: &str,
    image: helios_vault::ImageId,
    path: PathBuf,
    bundle: helios_template::Bundle,
    states: helios_node_core::image_states::ImageStates,
) -> Preparing {
    let (tx, ready) = std::sync::mpsc::channel();
    let file = path.clone();
    let sender = tx.clone();
    let photo = id.to_string();
    let spawned = std::thread::Builder::new()
        .name("helios-image-open".into())
        .spawn(move || {
            let _span = helios_core::trace::span("photo.open", || file.display().to_string());
            // The embedded preview on a thread of its own, beside the
            // decode, which no longer waits on it (darktable likewise
            // shows a raw's embedded JPEG while its pipe runs). Should the
            // development land first, the window has dropped this opening's
            // receiver and the late first paint goes nowhere.
            let first_file = file.clone();
            let first_sender = sender.clone();
            let _ = std::thread::Builder::new()
                .name("helios-first-paint".into())
                .spawn(move || {
                    let first = {
                        let _span = helios_core::trace::span("photo.first_paint", || {
                            first_file.display().to_string()
                        });
                        helios_gui::preview::first_paint(&first_file)
                    };
                    if let Some((graph, node)) = first {
                        let _ = first_sender.send(Ready::First(graph, node));
                    }
                });
            let decoded = helios_gui::warm::open(&states, &photo, &file, &bundle);
            let prepared = decoded.map(|(graph, node)| Prepared {
                path: file,
                image: Some(image),
                graph,
                node,
            });
            let _ = sender.send(Ready::Done(prepared));
        });
    if let Err(e) = spawned {
        let _ = tx.send(Ready::Done(Err(format!(
            "no thread to open the image: {e}"
        ))));
    }
    Preparing {
        path,
        library: Some(id.to_string()),
        ready,
    }
}

/// Starts making `path` ready: decoded through `bundle`'s network, and
/// imported into `vault` when there is one.
fn prepare(path: PathBuf, bundle: helios_template::Bundle, library: Option<Library>) -> Preparing {
    let (tx, ready) = std::sync::mpsc::channel();
    let file = path.clone();
    let sender = tx.clone();
    let spawned = std::thread::Builder::new()
        .name("helios-image-open".into())
        .spawn(move || {
            let _span = helios_core::trace::span("photo.open", || file.display().to_string());
            let prepared = image_graph(&file, &bundle).and_then(|(graph, node)| {
                let image = library
                    .map(|l| l.import_file(&file, seconds()))
                    .transpose()?;
                Ok(Prepared {
                    path: file,
                    image,
                    graph,
                    node,
                })
            });
            let _ = sender.send(Ready::Done(prepared));
        });
    if let Err(e) = spawned {
        let _ = tx.send(Ready::Done(Err(format!(
            "no thread to open the image: {e}"
        ))));
    }
    Preparing {
        path,
        library: None,
        ready,
    }
}

/// A file's name, as notices show it.
fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into(),
    )
}

/// What the status bar says while an image is made ready.
fn opening_notice(path: &Path) -> Message {
    Message::new("gui-image-opening", "Opening { $name }…").with("name", file_name(path))
}

/// What the status bar says once it is open.
fn opened_notice(path: &Path) -> Message {
    Message::new("gui-image-opened", "{ $name } is open").with("name", file_name(path))
}

/// Shows an image made ready: opened with its saved edit (and saved
/// there) when it is in the vault, else on its own.
fn show_prepared(
    shell: &mut Shell,
    persist: Option<&mut Persist>,
    prepared: Prepared,
) -> Result<(), String> {
    let Prepared {
        image, graph, node, ..
    } = prepared;
    match (persist, image) {
        (Some(persist), Some(image)) => persist
            .open_image(shell, image, graph, node, "output")
            .map(|_| ()),
        (persist, _) => {
            // `image.close`: the image of the library open before is
            // closed, its edit saved, before this file is shown.
            if let Some(persist) = persist {
                persist.close_image(shell, seconds_f64())?;
            }
            // Not in the library: no profile to offer.
            helios_gui::calibrate::set_offer(shell.values(), None);
            shell.set_view_source(graph, node, "output")
        }
    }
}

struct App {
    // Fields drop in this order; the marks time the quit's steps.
    persist: Option<Persist>,
    _persist_dropped: quit::MarkOnDrop,
    shell: Shell,
    _shell_dropped: quit::MarkOnDrop,
    /// What the viewport shows.
    shown: Option<Shown>,
    /// The start's last marks: the first frame, the first input answered.
    frames: start::Frames,
    /// The library being read, shown once it is.
    library_reading: Option<LibraryReading>,
    /// Images being made ready, opened in the viewport as each is.
    preparing: Vec<Preparing>,
    /// A photo's original being fetched from another node, opened once
    /// it is at hand (`helios_gui::remote_original`).
    fetching: Option<helios_gui::remote_original::Fetch>,
    /// The originals Compare's head renders and versions strips render
    /// from, asked of the photo-access layer
    /// (`helios_gui::compare_originals`); made with the library's node.
    compare_originals: Option<helios_gui::compare_originals::Originals>,
    /// The photos the darkroom shows and those near, said on the bus.
    photos: helios_node_core::warm::Lifecycle,
    /// Where the photos near are, for the warmer's recipe.
    warm_book: helios_gui::warm::Book,
    /// Decodes the photos near ahead; ends with the application.
    warmer: helios_node_core::warm::Warmer,
    /// The darkroom was open at the last pass: left, its photos are said
    /// hidden.
    in_darkroom: bool,
    /// An open in progress holds the router's background work back from
    /// its start to its preview (no warm-up slips in between its decode
    /// and its preview's asks), with when it began and the preview's
    /// last render number then.
    opening: Option<(
        helios_node_core::image_states::BackgroundHold,
        std::time::Instant,
        Option<u64>,
    )>,
    /// Starts the exports the shell asks for (`export.run`, on
    /// `export.start`, holds it weakly); the node runs them. Held here: it
    /// ends with the application.
    _exporter: Option<Arc<helios_gui::export::Exporter>>,
    /// The workspace's network changed, heard by `darkroom.network`.
    network_changed: std::rc::Rc<std::cell::Cell<bool>>,
    /// Why an export asked for did not start, heard from its thread.
    export_refused: (
        std::sync::mpsc::Sender<String>,
        std::sync::mpsc::Receiver<String>,
    ),
    /// macOS's global menu bar.
    #[cfg(target_os = "macos")]
    menu_bar: helios_gui::macos::MenuBar,
    /// The boot splash, drawn until the start's steps are done.
    boot: splash::Boot,
    /// The end splash and its steps, from the frame that saw the quit.
    end: Option<splash::End<App>>,
    /// The end's steps, in order: the quit request's listeners and the
    /// host's own (`helios.app.quit`, `Shell::end_steps`).
    end_steps: Vec<String>,
    /// The node's quit, followed by the end splash.
    node_end: Option<std::rc::Rc<std::cell::RefCell<helios_gui::app_quit::NodeEnd>>>,
    /// The interface's settings were saved by the end's step.
    shell_exited: bool,
    _rest_dropped: quit::MarkOnDrop,
}

impl Drop for App {
    fn drop(&mut self) {
        quit::mark("application dropping");
    }
}

impl App {
    /// Opens an image the library activated (Enter, a double click) in
    /// the viewport, from the copy the photo-access layer picks (its
    /// `original`: a disk here, a card, the cached original): made ready
    /// off the window's thread, a raw's embedded preview drawn until it
    /// is developed ([`App::open_prepared`]); its large thumbnail (the
    /// cache's 1024 px entry) drawn before either. Its original on
    /// another node is fetched first; one that cannot come says the
    /// layer's reason over its greyed thumbnail.
    fn open_from_library(&mut self, id: &str) -> Result<(), String> {
        use helios_gui::remote_original::Opening;
        let bundle = self.bundle();
        let image = helios_vault::ImageId::from_hex(id)?;
        let source = self.originals().ok_or("no library open")?;
        // A newer opening replaces one still being made ready or fetched.
        self.preparing.retain(|p| p.library.is_none());
        self.fetching = None;
        match helios_gui::remote_original::open(source, id, image) {
            Opening::File(path) => self.open_library_file(id, image, path, bundle),
            // On another node: its original fetched first, off this
            // thread, its thumbnail drawn meanwhile with the fetch's
            // progress over it.
            Opening::Fetch(fetch) => {
                self.shell.open_from_library(Some(id));
                self.fetching = Some(fetch);
            }
            Opening::Unavailable(reason) => {
                self.shell.open_from_library(Some(id));
                let notice = helios_gui::remote_original::unavailable_notice(&reason, |m| {
                    self.shell.text(m)
                });
                self.shell.viewport_mut().set_notice(Some(notice));
            }
        }
        Ok(())
    }

    /// The originals of the library's photos, asked of its node's
    /// photo-access layer; none with no library open.
    fn originals(&self) -> Option<Arc<helios_gui::remote_original::NodeSource>> {
        let persist = self.persist.as_ref()?;
        let cache_max = helios_gui::remote_original::cache_max(self.shell.app().handle());
        Some(Arc::new(helios_gui::remote_original::NodeSource::new(
            persist.node().clone(),
            self.shell
                .app()
                .handle()
                .service(&egui_pop::api::jobs::JOBS),
            cache_max,
        )))
    }

    /// Opens photo `id` of the library from its file `path`, off the
    /// window's thread (`prepare_library`).
    fn open_library_file(
        &mut self,
        id: &str,
        image: helios_vault::ImageId,
        path: PathBuf,
        bundle: helios_template::Bundle,
    ) {
        let states = self.shell.image_states().clone();
        let rendered = self.shell.preview().latest().map(|(n, _)| n);
        self.opening = Some((
            states.hold_background(),
            std::time::Instant::now(),
            rendered,
        ));
        self.preparing
            .push(prepare_library(id, image, path, bundle, states));
        self.say_around(id);
        // Its large thumbnail drawn until its render is complete.
        self.shell.open_from_library(Some(id));
    }

    /// Follows the original being fetched from another node: its progress
    /// over the photo's thumbnail, its node offline said there, the photo
    /// opened once it is at hand. Whether it still comes.
    fn follow_fetch(&mut self, ctx: &egui::Context) -> bool {
        use helios_node_core::photo_access::Reason;
        let Some(fetch) = &mut self.fetching else {
            return false;
        };
        if fetch.ended() {
            return false;
        }
        let step = fetch.follow(ctx, &mut self.shell.viewport_mut());
        // The 1024 px thumbnail its node rendered, ahead of the original:
        // drawn while the original comes.
        if let Some(large) = fetch.take_large()
            && let Some(loader) = THUMB_LOADER
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_ref()
        {
            loader.large_from(&fetch.id, large);
        }
        match step {
            Err(Reason::Coming { .. }) => true,
            // Said over the greyed thumbnail; kept until another opening.
            Err(Reason::NodeOffline { .. }) => false,
            Ok(path) => {
                let (id, image) = (fetch.id.clone(), fetch.image);
                self.fetching = None;
                let bundle = self.bundle();
                self.open_library_file(&id, image, path, bundle);
                false
            }
            Err(why) => {
                self.fetching = None;
                self.shell.viewport_mut().await_stand_in(false);
                // The fetch's own error, as it said it.
                let said = match why {
                    Reason::FetchFailed { detail, .. } => detail,
                    other => self.shell.text(helios_gui::no_picture::words(&other)),
                };
                self.shell.notify(helios_gui::dialogs::Level::Error, said);
                false
            }
        }
    }

    /// Says `id` shown and its neighbours in the Library's order near
    /// (`helios.photo.*`), the photos leaving said hidden: the warmer
    /// decodes the near ones ahead, from the files and network kept in
    /// the book. Their files are asked of the photo-access layer
    /// ([`helios_gui::warm::near`]): a neighbour held only on another
    /// node has its original fetched meanwhile, warmed once at hand.
    fn say_around(&mut self, id: &str) {
        let order = self.shell.library().shown();
        let Some(at) = order.iter().position(|o| o == id) else {
            self.photos
                .publish(self.shell.image_states().bus(), Some(id), &[]);
            return;
        };
        let bundle = self.bundle();
        let around = [at.checked_sub(1), Some(at + 1)];
        let others: Vec<String> = around
            .into_iter()
            .flatten()
            .filter_map(|i| order.get(i).cloned())
            .collect();
        let found = self
            .originals()
            .map(|source| helios_gui::warm::near(&*source, &others))
            .unwrap_or_default();
        let near: Vec<String> = found.iter().map(|(id, _)| id.clone()).collect();
        let book = found
            .into_iter()
            .map(|(other, path)| (other, path, bundle.clone()));
        self.warm_book.set(book);
        self.photos
            .publish(self.shell.image_states().bus(), Some(id), &near);
    }

    /// Lets the router's background work go once the open is over: its
    /// image made ready and its preview rendered (or past [`OPEN_HOLD`]).
    /// The darkroom left, its photos are said hidden: their warm-ups are
    /// withdrawn. In the darkroom, the photos near are framed at its
    /// viewport's size: once a new size settles, the frames rendered at
    /// the old one go and the photos near are warmed again.
    fn follow_photos(&mut self, ctx: &egui::Context) {
        if let Some((_, since, rendered)) = &self.opening {
            let preview = self.shell.preview();
            let opened = !self.preparing.iter().any(|p| p.library.is_some())
                && preview.latest().map(|(n, _)| n) != *rendered
                && preview.status() != helios_gui::preview::Status::Busy;
            if opened || since.elapsed() > OPEN_HOLD {
                self.opening = None;
            }
        }
        let in_darkroom = contexts::darkroom(self.shell.app().handle()).is_some();
        if self.in_darkroom && !in_darkroom {
            self.warm_book.set([]);
            self.photos
                .publish(self.shell.image_states().bus(), None, &[]);
        }
        self.in_darkroom = in_darkroom;
        if in_darkroom {
            let view = self.shell.viewport().display();
            let now = std::time::Instant::now();
            if let Some(view) = view
                && self.warm_book.follow_view(view, now)
            {
                self.shell
                    .image_states()
                    .evict_kind(helios_node_core::image_states::StateKind::Framed);
                self.warmer.rewarm();
            }
            if let Some(wait) = self.warm_book.view_pending(now) {
                ctx.request_repaint_after(wait);
            }
        }
    }

    /// The darkroom the workspace was left in, its image opened again;
    /// left, with a word, when the image cannot be.
    fn restore_darkroom(&mut self) {
        let Some(opened) = contexts::darkroom(self.shell.app().handle()) else {
            return;
        };
        let opening = match &opened {
            Opened::Image(id) => self.open_from_library(id),
            Opened::File(path) => self.open(Open::Image(path.clone())),
        };
        if let Err(e) = opening {
            log::warn!(
                target: "helios",
                "the darkroom left open on {opened:?} is not restored, back to the place under it: {e}"
            );
            contexts::leave_darkroom(
                self.shell.app().handle(),
                &egui_pop::model::commands::Origin::User,
            );
            self.shell.notify(
                helios_gui::dialogs::Level::Warning,
                contexts::not_reopened(&e),
            );
        }
    }

    /// The workspace's network and the rest of its state.
    fn bundle(&self) -> helios_template::Bundle {
        self.shell
            .workspace_bundle()
            .unwrap_or_else(helios_template::workspace::blank)
    }

    /// Renders the head versions the library asked for (the Compare
    /// panel's raws), each on a thread of its own, and the versions the
    /// versions strips asked for, on one background thread, each kept in
    /// the thumbnails' cache: through the viewport's engine, sent back to
    /// the library. Their originals are asked of the photo-access layer
    /// (`helios_gui::compare_originals`): one on another node is fetched
    /// first, one that cannot come says why over its pane.
    fn render_compare(&mut self, ctx: &egui::Context) {
        if self.compare_originals.is_none() {
            let Some(source) = self.originals() else {
                // No library open: nothing to render from.
                let mut library = self.shell.library_mut();
                library.take_head_requests();
                library.take_version_requests();
                return;
            };
            self.compare_originals = Some(helios_gui::compare_originals::Originals::new(source));
        }
        let Some(originals) = self.compare_originals.as_mut() else {
            return;
        };
        let ready = originals.follow(&mut self.shell.library_mut());
        if ready.busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        let Some(persist) = &self.persist else {
            return;
        };
        let (reader, engine, bundle) =
            (persist.reader(), self.shell.render_engine(), self.bundle());
        let sink = self.shell.library().head_sink();
        for (id, size, path) in ready.heads {
            let to = sink.clone();
            let spawned = helios_gui::head_render::spawn(
                reader.clone(),
                engine.clone(),
                bundle.clone(),
                path,
                id.clone(),
                size,
                move |r| to.send(r),
            );
            if let Err(e) = spawned {
                sink.send(helios_gui::head_render::HeadRender {
                    id,
                    version: None,
                    size,
                    image: Err(e),
                });
            }
        }
        if ready.versions.is_empty() {
            return;
        }
        let sink = self.shell.library().version_sink();
        let jobs = ready.versions;
        let to = sink.clone();
        let spawned = helios_gui::head_render::spawn_versions(
            reader,
            engine,
            bundle,
            THUMB_CACHE.get().cloned().flatten(),
            jobs.clone(),
            move |r| to.send(r),
        );
        if let Err(e) = spawned {
            for job in jobs {
                sink.send(helios_gui::head_render::VersionRender {
                    id: job.id,
                    version: job.version,
                    picture: Err(e.clone()),
                });
            }
        }
    }

    /// Opens what the viewport shows again, through the workspace's
    /// network as it is now.
    fn reopen(&mut self) -> Result<(), String> {
        match self.shown.take() {
            Some(Shown::Library(id)) => self.open_from_library(&id),
            Some(Shown::File(path)) => self.open(Open::Image(path)),
            None => Ok(()),
        }
    }

    /// Shows the library once it is read; whether it is still being read.
    fn show_library_read(&mut self) -> bool {
        use std::sync::mpsc::TryRecvError;
        let Some(reading) = &self.library_reading else {
            return false;
        };
        let read = match reading.try_recv() {
            Ok(read) => read,
            Err(TryRecvError::Empty) => return true,
            Err(TryRecvError::Disconnected) => {
                Err("the library's reading stopped (a panic)".to_string())
            }
        };
        self.library_reading = None;
        let shown = read.and_then(|rows| {
            let count = rows.len();
            match &self.persist {
                Some(persist) => show_library(&mut self.shell, persist, rows).map(|()| count),
                None => Ok(count),
            }
        });
        match shown {
            Ok(count) => {
                start::mark("library shown");
                // The status bar said it was being read.
                self.shell.notify_from(
                    helios_gui::notices::Source::System,
                    helios_gui::dialogs::Level::Info,
                    Message::new("gui-library-read", "{ $count } images in the library")
                        .with("count", count),
                );
            }
            Err(e) => self.shell.notify_from(
                helios_gui::notices::Source::System,
                helios_gui::dialogs::Level::Error,
                format!("cannot fill the library: {e}"),
            ),
        }
        false
    }

    /// Opens the images made ready since the last frame; whether some are
    /// still being made ready.
    fn open_prepared(&mut self) -> bool {
        use std::sync::mpsc::TryRecvError;
        let mut i = 0;
        while i < self.preparing.len() {
            let done = match self.preparing[i].ready.try_recv() {
                Ok(Ready::First(graph, node)) => {
                    // `image.close`: the image open before is closed (its
                    // edit saved) before anything of this one is drawn.
                    // Refused (its edit could not be saved), it stays
                    // open and this opening is dropped.
                    let closed = self
                        .persist
                        .as_mut()
                        .map_or(Ok(()), |p| p.close_image(&mut self.shell, seconds_f64()));
                    if let Err(e) = closed {
                        let Preparing { library, .. } = self.preparing.remove(i);
                        if library.is_some() {
                            self.shell.open_from_library(None);
                        }
                        self.shell.notify(helios_gui::dialogs::Level::Warning, e);
                        continue;
                    }
                    if let Err(e) = self.shell.set_first_paint(graph, node) {
                        warn(&format!("no first paint: {e}"));
                    }
                    i += 1;
                    continue;
                }
                Ok(Ready::Done(Ok(prepared))) => {
                    let path = prepared.path.clone();
                    show_prepared(&mut self.shell, self.persist.as_mut(), prepared)
                        .map_err(|e| format!("{}: {e}", path.display()))
                }
                Ok(Ready::Done(Err(e))) => Err(e),
                Err(TryRecvError::Empty) => {
                    i += 1;
                    continue;
                }
                Err(TryRecvError::Disconnected) => Err(format!(
                    "{}: its opening stopped (a panic)",
                    self.preparing[i].path.display()
                )),
            };
            let Preparing { path, library, .. } = self.preparing.remove(i);
            if let Some(id) = library {
                self.library_opened(&id, done);
                continue;
            }
            match done {
                Ok(()) => {
                    start::mark("image opened");
                    // The status bar said it was being opened.
                    self.shell
                        .notify(helios_gui::dialogs::Level::Info, opened_notice(&path));
                    // The darkroom on it, under the place the user was in.
                    contexts::open(
                        self.shell.app().handle(),
                        &Opened::File(path.clone()),
                        &egui_pop::model::commands::Origin::User,
                    );
                    self.shown = Some(Shown::File(path));
                }
                Err(e) => {
                    // The darkroom restored on it is left: back where the
                    // user came from.
                    let handle = self.shell.app().handle();
                    if contexts::darkroom(handle) == Some(Opened::File(path)) {
                        contexts::leave_darkroom(handle, &egui_pop::model::commands::Origin::User);
                        self.shell.notify(
                            helios_gui::dialogs::Level::Warning,
                            contexts::not_reopened(&e),
                        );
                    } else {
                        self.shell.notify(helios_gui::dialogs::Level::Error, e);
                    }
                }
            }
        }
        !self.preparing.is_empty()
    }

    /// An image of the library made ready: shown in the darkroom, or the
    /// error said (a darkroom restored on it is left).
    fn library_opened(&mut self, id: &str, done: Result<(), String>) {
        match done {
            Ok(()) => {
                self.shown = Some(Shown::Library(id.to_string()));
                contexts::open(
                    self.shell.app().handle(),
                    &Opened::Image(id.to_string()),
                    &egui_pop::model::commands::Origin::User,
                );
            }
            Err(e) => self.shell.library_open_failed(id, &e),
        }
    }

    /// Opens what a later launch or a link asked for: an image in the
    /// viewport, a workspace in a window of its own (none for the one
    /// this window shows).
    fn open(&mut self, open: Open) -> Result<(), String> {
        match open {
            Open::Image(path) => {
                // Made ready off the window's thread, opened once it is.
                self.shell
                    .notify(helios_gui::dialogs::Level::Info, opening_notice(&path));
                let library = self.persist.as_ref().map(|p| p.library().clone());
                self.preparing.push(prepare(path, self.bundle(), library));
                Ok(())
            }
            Open::Workspace(dir) => {
                let dir = dir.canonicalize().unwrap_or(dir);
                if self.shell.workspace() == Some(helios_gui::host::workspace_key(&dir)) {
                    Ok(())
                } else {
                    self.shell
                        .run(
                            "workspace.open",
                            serde_json::json!({ "path": dir }),
                            helios_shell::commands::Origin::User,
                        )
                        .map(|_| ())
                }
            }
        }
    }
}

/// The end's host step saving what the user changed.
const END_CHANGES: &str = "helios.end.changes";

/// The end's host step saving the interface's settings.
const END_INTERFACE: &str = "helios.end.interface";

/// The last quit's report, taken at the start: what it cut, logged and
/// told (`helios_gui::app_quit::ShutdownReport`).
fn last_quit(shell: &mut Shell) {
    let Some(report) = helios_gui::app_quit::ShutdownReport::take(&helios_gui::shell::config_dir())
    else {
        return;
    };
    if report.clean() {
        log::debug!(target: "helios::quit", "the last quit ended cleanly");
        return;
    }
    let lines = report.lines();
    for line in &lines {
        log::warn!(target: "helios::quit", "{line}");
    }
    shell.notify_from(
        helios_gui::notices::Source::System,
        helios_gui::dialogs::Level::Warning,
        Message::new("gui-last-quit-cut", "The last quit cut short: { $what }")
            .with("what", lines.join("; ")),
    );
}

/// How long the work after the window waits for the start's work to hand
/// the library's node over (a window closed while the library opens,
/// its migrations included): past it, the process ends without stopping
/// the node.
const BOOT_HANDOVER: std::time::Duration = std::time::Duration::from_mins(2);

impl App {
    /// Helios quits: the window stays and shows the end splash, its steps
    /// run (the shell draws no more: work waiting for a frame, thumbnails
    /// or tiles, is left), and the window closes once they are done.
    fn closing(&mut self, ctx: &egui::Context) {
        quit::requested();
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        let node = self.shell.node_link();
        // Every step in order, one per frame: the quit request's
        // listeners, each its own turn (`helios.app.quit`), and the two
        // host steps, which need the window's state, marked as such.
        let host = |step: Message| {
            Message::new("gui-end-host-step", "{ $step } (window)")
                .with("step", helios_gui::i18n::text(ctx, step))
        };
        let steps = self.shell.end_steps(&[END_CHANGES, END_INTERFACE]);
        // How long the end may last before Helios quits anyway, as if
        // "Quit now" was chosen: the steps' declared deadlines and the
        // node's stop, under a ceiling (a step that never ends does not
        // hold the window).
        let limit = helios_gui::app_quit::end_limit(
            &steps,
            helios_gui::ending::WINDOW_SHARE,
            node.as_ref().map_or(
                std::time::Duration::ZERO,
                helios_gui::node::Link::stop_deadline,
            ),
        );
        let mut end = splash::End::new(phases::end().clone()).give_up_after(limit);
        self.end_steps = steps.iter().map(|s| s.id.clone()).collect();
        for (turn, step) in steps.into_iter().enumerate() {
            end = match (step.host, step.id.as_str()) {
                (true, END_CHANGES) => end.then(
                    host(Message::new("gui-end-changes", "Saving your changes")),
                    |app: &mut App| {
                        app.save_changes();
                        app.shell.quit_host_step_done(END_CHANGES);
                    },
                ),
                (true, _) => end.then(
                    host(Message::new(
                        "gui-end-interface",
                        "Saving the interface settings",
                    )),
                    |app: &mut App| {
                        app.exit_shell();
                        app.shell.quit_host_step_done(END_INTERFACE);
                    },
                ),
                (false, id) => {
                    let id = id.to_owned();
                    end.then(helios_gui::app_quit::label(&id), move |app: &mut App| {
                        app.shell.quit_turn(turn, &id);
                    })
                }
            };
        }
        // The node closes the library once the GUI is gone, as its own
        // quit request (`helios.node.quit`): each of its listeners gets
        // its row as the node says it begins, and what it did goes in
        // the end's report.
        if let Some(link) = node {
            let follow = link.follow_quit().map(|facts| {
                std::rc::Rc::new(std::cell::RefCell::new(helios_gui::app_quit::NodeEnd::new(
                    facts,
                    phases::end().clone(),
                )))
            });
            self.node_end.clone_from(&follow);
            end = end.waiting_for(move || {
                // Stopped read first: what the node said before it
                // stopped is then all there to read.
                let stopped = link.stopped();
                if let Some(follow) = &follow {
                    follow.borrow_mut().pump();
                }
                stopped
            });
        }
        self.end = Some(end);
        quit::mark("end splash begun");
        ctx.request_repaint();
    }

    /// What the user changed, sent to the node's vault: the node's
    /// answers waited for, nothing changed is left unwritten.
    fn save_changes(&mut self) {
        if let Some(persist) = &mut self.persist {
            let _stall = helios_gui::stall::section("vault written (closing frame)");
            persist.frame_settled(&mut self.shell, seconds_f64());
            quit::mark("vault written (closing frame)");
        }
    }

    /// egui-pop's exit (the workspace saved, `save_workspace`, then the
    /// `app.exit` step saves the interface's settings and keys). The GUI
    /// client disconnects at the next turn (`helios.quit.client`): the
    /// node, asked to quit, closes the vault once its last client is gone.
    fn exit_shell(&mut self) {
        if !std::mem::replace(&mut self.shell_exited, true) {
            if let Err(e) = self.shell.exit() {
                warn(&format!("cannot save the interface's settings: {e}"));
            }
            quit::mark("interface settings, keys and layout saved");
        }
    }

    /// The end splash's pass: whether the window may close.
    fn ending(&mut self, ui: &mut egui::Ui) {
        let Some(mut end) = self.end.take() else {
            return;
        };
        let was = end.outcome();
        let outcome = end.pass(ui, self);
        let ctx = ui.ctx().clone();
        if outcome == Ending::Running {
            // A close asked again while the end runs waits for it.
            if ctx.input(|i| i.viewport().close_requested()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
        } else if was == Ending::Running {
            if outcome == Ending::QuitNow {
                QUIT_NOW.store(true, Ordering::SeqCst);
                quit::mark("end splash: quit now");
            } else {
                quit::mark("end splash done");
            }
            // What the end did, on the journal and for the next start.
            let steps: Vec<&str> = self.end_steps.iter().map(String::as_str).collect();
            if let Some(follow) = &self.node_end {
                let mut follow = follow.borrow_mut();
                follow.pump();
                if let Some(ended) = follow.ended() {
                    self.shell.quit_node_ended(ended);
                }
            }
            let report = self.shell.end_report(&steps);
            if let Err(e) = report.write(&helios_gui::shell::config_dir()) {
                warn(&format!("the quit's report cannot be written: {e}"));
            }
            ENDED.store(true, Ordering::SeqCst);
            // The main window's `window.close` already ran on the bus (it
            // started the end splash, its close cancelled while the end
            // ran): the host now lets the system window go.
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        self.end = Some(end);
    }
}

impl eframe::App for App {
    /// Every pass, the end splash's included: the bus's local listeners
    /// that other threads queued for this one run.
    fn logic(&mut self, _ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.shell_exited {
            self.shell.run_pending();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let _stall = helios_gui::stall::frame("the main window's pass");
        if self.end.is_some() {
            start::trace_frame("end splash drawn");
            self.ending(ui);
            return;
        }
        if QUIT_ASKED.swap(false, Ordering::SeqCst) {
            // The system's end of session quits without a question.
            if SESSION_ENDING.load(Ordering::SeqCst) {
                self.shell.session_ending();
            }
            let _ = self.shell.run(
                "workbench.quit",
                serde_json::Value::Null,
                helios_shell::commands::Origin::User,
            );
        }
        if ui.ctx().input(|i| i.viewport().close_requested()) {
            // The application's life is the shell's policy, not the main
            // window's: closed while another window is open, that window
            // moves into it and Helios goes on (egui-pop's rule, in the
            // shell's pass below); Quit, the last window closed and the
            // system's end of session end it.
            let closing = if SESSION_ENDING.load(std::sync::atomic::Ordering::SeqCst) {
                self.shell.session_ending();
                Closing::Quit
            } else {
                self.shell.main_window_closing(ui.ctx())
            };
            match closing {
                Closing::Moved => {}
                // A question first, or the last window closed on macOS
                // (hidden, Helios goes on): nothing drawn in this pass.
                Closing::Kept | Closing::Hidden => return,
                Closing::Quit => {
                    self.closing(ui.ctx());
                    self.ending(ui);
                    return;
                }
            }
        }
        if !self.boot.pass(ui) {
            start::trace_frame("boot splash drawn");
            return;
        }
        start::mark_in_first_frame("egui's pass begun (fonts ready)");

        {
            let _stall = helios_gui::stall::section("the shell's pass");
            self.shell.ui(ui);
        }
        #[cfg(target_os = "macos")]
        self.menu_bar.pass(&mut self.shell, ui.ctx());
        // The GPU path is installed by now: the image's own surface
        // follows the Wide-gamut preview setting.
        let frame: &eframe::Frame = frame;
        if let Some(rs) = frame.wgpu_render_state() {
            self.shell.follow_image_surface(ui.ctx(), rs, frame);
        }
        for open in self.shell.take_opens() {
            if let Err(e) = self.open(open) {
                self.shell.notify(helios_gui::dialogs::Level::Error, e);
            }
        }
        // The workspace's network changed (an edit, a reset, an import,
        // an undo), heard by `darkroom.network` on `workspace.applied`:
        // the image goes through it in place, its values and history
        // kept; opened again when the new network cannot take it.
        if self.network_changed.take() {
            match self.shell.keep_image_open() {
                Ok(true) => {
                    if let Some(persist) = &mut self.persist {
                        persist.follow_graph(&self.shell);
                    }
                }
                Ok(false) => {}
                Err(_) => {
                    if let Err(e) = self.reopen() {
                        self.shell.notify(helios_gui::dialogs::Level::Error, e);
                    }
                }
            }
        }
        let reading = self.show_library_read();
        if self.open_prepared() || reading {
            // Back soon for what is still being read or made ready.
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(30));
        }
        // Imports from the workspace's source, and duplicates the user
        // chose to keep, imported again.
        let mut imports = self.shell.take_imports();
        imports.extend(self.shell.duplicates_mut().take_imports());
        for args in imports {
            let _ = self.shell.run(
                helios_gui::shell::IMPORT_COMMAND,
                args,
                helios_shell::commands::Origin::User,
            );
        }
        // Exports are started by `export.run` in the pass they are asked
        // in; a plan that fails on its thread comes back here.
        while let Ok(e) = self.export_refused.1.try_recv() {
            self.shell.notify(
                helios_gui::dialogs::Level::Error,
                Message::new("gui-export-failed", "The export did not start: { $error }")
                    .with("error", e),
            );
        }
        self.render_compare(ui.ctx());
        self.follow_fetch(ui.ctx());
        self.follow_photos(ui.ctx());
        // A photo opened in a gallery goes through `photo.show`, where
        // the double-click strategy picks its surface; one sent to the
        // Image (by it, the "Show in" menu or an agent) opens here.
        let activated = self.shell.library_mut().take_activated();
        if let Some(id) = activated {
            self.shell.show_activated(&id);
        }
        if let Some(id) = self.shell.take_show_in_image()
            && let Err(e) = self.open_from_library(&id)
        {
            self.shell.notify(helios_gui::dialogs::Level::Error, e);
        }
        // A Darkroom took the turn at the edit: its photo opened again
        // (`helios_gui::darkrooms`).
        if let Some(id) = self.shell.take_darkroom_open()
            && let Err(e) = self.open_from_library(&id)
        {
            self.shell.notify(helios_gui::dialogs::Level::Error, e);
        }
        if let Some(persist) = &mut self.persist {
            {
                let _stall = helios_gui::stall::section("the library's changes sent to the vault");
                persist.frame(&mut self.shell, seconds_f64());
            }
            // What changed in the library (an import, an undo, a scan,
            // another client) passed once through `library.changed`
            // inside `frame`: the volumes, the Library read again, the
            // albums, the stacks. The library read again: its thumbnails.
            if let Some(files) = persist.take_filled() {
                show_thumbnails(&mut self.shell, persist, &files);
            }
            // Thumbnails fetched from other nodes: their cells reloaded.
            let arrived = persist.take_thumbs_arrived();
            if !arrived.is_empty() {
                thumbnails_arrived(&mut self.shell, &arrived);
            }
            // Thumbnails asked made again: dropped and read on the pool.
            if let Some(loader) = THUMB_LOADER
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_ref()
            {
                helios_gui::thumbnails::regenerate(&mut self.shell, loader);
            }
            // A call still with the node (a write, a read of the library):
            // its answer is picked up at a coming frame.
            if persist.busy() {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(16));
            }
            // While a gesture goes on, come back to save it in time.
            if self.shell.values().lock().is_ok_and(|v| v.uncommitted()) {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs_f64(
                        helios_gui::persist::FLUSH_SECONDS,
                    ));
            }
        }
        start::trace_frame("main window built");
        if !self.frames.done() {
            let ctx = ui.ctx().clone();
            let saw_input = ctx.input(start::saw_input);
            self.frames.end(saw_input, || ctx.request_repaint());
        }
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        start::trace_frame(if raw_input.viewport_id == egui::ViewportId::ROOT {
            "main window begins"
        } else {
            "another window begins"
        });
        self.frames.begin();
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        helios_gui::display::CLEAR_COLOR.to_normalized_gamma_f32()
    }

    fn on_exit(&mut self) {
        quit::mark("on_exit");
        // Done by the end splash's step, unless eframe ended otherwise.
        self.exit_shell();
    }
}

/// Saves the profile the workspace uses as the application closes
/// (egui-pop's `on_exit`), keeping what else the file says (the template
/// it was made from); egui-pop's `app.exit` step saves its layout.
fn save_workspace(dir: &Path, app: &egui_pop::api::AppHandle) {
    let profile = app.context().get("heliosProfile").to_string();
    let file = dir.join("workspace.json");
    let mut pointer = helios_gui::templates::read_json(&file);
    pointer["profile"] = serde_json::json!(profile);
    let saved =
        std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&file, pointer.to_string()));
    if let Err(e) = saved {
        warn(&format!("cannot save {}: {e}", file.display()));
    }
    quit::mark("workspace profile saved");
}

/// How long the window waits for the window manager's focus mode: past
/// it, the window opens as click to focus.
const FOCUS_MODE_DEADLINE: std::time::Duration = std::time::Duration::from_millis(250);

/// The window manager's focus mode, being read on a thread of its own (a
/// child process on Linux: `gsettings`, `kreadconfig`) from the start on.
struct FocusReading {
    started: std::time::Instant,
    read: std::sync::mpsc::Receiver<SystemFocus>,
}

fn read_focus_mode() -> FocusReading {
    let (tx, read) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("helios-focus-mode".into())
        .spawn(move || {
            let _ = tx.send(egui_pop::core::focus_mode::read_system());
        });
    FocusReading {
        started: std::time::Instant::now(),
        read,
    }
}

/// The focus mode read, waited for until [`FOCUS_MODE_DEADLINE`] after
/// the reading started; click to focus past it (said in the log).
fn focus_mode(reading: &FocusReading) -> SystemFocus {
    let left = FOCUS_MODE_DEADLINE.saturating_sub(reading.started.elapsed());
    reading.read.recv_timeout(left).unwrap_or_else(|_| {
        warn("the window manager's focus mode was not read in time: click to focus");
        SystemFocus::default()
    })
}

/// The nodes `--node NAME=INSPECT[,CONTROL]` names, their `tcp://`
/// addresses with the token of `--token-file FILE`, else `HELIOS_TOKEN`.
fn node_links(args: &[String]) -> Result<Vec<helios_gui::relay::NodeLink>, String> {
    let value = |flag: &str| -> Result<Vec<&String>, String> {
        let mut values = Vec::new();
        for (i, a) in args.iter().enumerate() {
            if a == flag {
                values.push(
                    args.get(i + 1)
                        .ok_or_else(|| format!("{flag} takes a value"))?,
                );
            }
        }
        Ok(values)
    };
    let token = match value("--token-file")?.last() {
        Some(file) => Some(
            std::fs::read_to_string(file.as_str())
                .map_err(|e| format!("--token-file {file}: {e}"))?
                .trim()
                .to_string(),
        ),
        None => std::env::var("HELIOS_TOKEN").ok(),
    };
    value("--node")?
        .into_iter()
        .map(|link| helios_gui::relay::NodeLink::parse(link, token.as_deref()))
        .collect()
}

/// Windows: a window program has no console of its own. Started from a
/// terminal with its output not redirected, it attaches to the terminal's
/// console, so `--version`, `--snapshot` and errors print there; with its
/// output redirected (a pipe, a file), it writes there as is.
#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "two Win32 calls that take and return plain values"
)]
fn attach_parent_console() {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE,
    };
    // SAFETY: neither call takes a pointer; GetStdHandle reads the
    // process's standard handle, AttachConsole fails harmlessly when the
    // parent has no console (started from Explorer).
    unsafe {
        let out = GetStdHandle(STD_OUTPUT_HANDLE);
        if out.is_null() || out == INVALID_HANDLE_VALUE {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

fn main() -> Result<(), String> {
    #[cfg(windows)]
    attach_parent_console();
    let args: Vec<String> = std::env::args().skip(1).collect();
    // The command line is checked before anything opens: `--help` and
    // `--version` print and end, a flag Helios does not know ends with
    // the usage (exit code 2), so a typo never opens the real data.
    {
        // A closed stdout is no panic: on Windows a shell may not wait
        // for a windowed program and close the pipe first.
        use std::io::Write;
        let refuse = |error: &str| -> ! {
            let mut err = std::io::stderr();
            let _ = writeln!(err, "helios-gui: {error}\n\n{}", helios_gui::cli::USAGE);
            let _ = err.flush();
            std::process::exit(2)
        };
        match helios_gui::cli::parse(&args) {
            Err(e) => refuse(&e),
            Ok(helios_gui::cli::Asked::Help) => {
                let mut out = std::io::stdout();
                let _ = write!(out, "{}", helios_gui::cli::USAGE);
                let _ = out.flush();
                return Ok(());
            }
            Ok(helios_gui::cli::Asked::Version) => {
                let mut out = std::io::stdout();
                let _ = writeln!(out, "helios-gui {}", env!("HELIOS_VERSION"));
                let _ = out.flush();
                return Ok(());
            }
            Ok(helios_gui::cli::Asked::Run) => {}
        }
        // The profile's folders, set while this is the only thread
        // (`data_profile::apply` sets environment variables).
        let profile = helios_gui::data_profile::named(&args, |n| std::env::var(n).ok())
            .unwrap_or_else(|e| refuse(&e));
        helios_gui::data_profile::apply(profile).unwrap_or_else(|e| refuse(&e));
    }
    start::begin();
    let _open_trace = start::open_trace();
    if let [flag, target, out] = args.as_slice()
        && flag == "--snapshot"
    {
        let shell = Shell::new(helios_panels(), None);
        let mut harness = headless::harness(shell, egui::vec2(1280.0, 800.0));
        let image = headless::snapshot(&mut harness, target)?;
        return helios_gui::snapshot::save(&image, Path::new(out));
    }
    // One Helios per user: a later launch hands over and exits.
    let instance = if args.iter().any(|a| a == platform::NEW_INSTANCE) {
        Instance::detached(Launch::current())
    } else {
        // Started by a restart: the Helios quitting may still hold the
        // instance socket, so wait for it to go rather than hand over to it.
        let restarted = std::env::var_os(RESTARTED).is_some();
        let deadline = std::time::Instant::now() + RESTART_WAIT;
        loop {
            match instance::single(&platform::instance_id()) {
                Ok(Single::Handed) if restarted && std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
                Ok(Single::Handed) if restarted => {
                    eprintln!(
                        "helios-gui: the Helios before the restart still runs after {} s, running on its own",
                        RESTART_WAIT.as_secs()
                    );
                    break Instance::detached(Launch::current());
                }
                Ok(Single::Handed) => {
                    eprintln!("helios-gui: handed over to the running Helios");
                    return Ok(());
                }
                Ok(Single::First(first)) => break first,
                Err(e) => {
                    eprintln!("helios-gui: no single instance ({e}), running on its own");
                    break Instance::detached(Launch::current());
                }
            }
        }
    };
    start::mark("instance check");
    // The log file from here on: what Helios says before its window
    // opens reaches it too.
    let _ = platform::file_logs();
    let ending = listen_for_ending();
    // A frame holding the interface's thread too long leaves a trace in
    // the log and the crash folder (`helios_gui::stall`).
    let _stall_watchdog = helios_gui::stall::Watchdog::start(platform::crash_dir());
    // The window draws with the process's one device, which the engine
    // computes on (see `helios_gui::shell::wgpu_setup`): opened on a
    // thread while the settings, the vault and the shell are read, as
    // nothing else uses the GPU before the window.
    let gpu_opening = std::thread::Builder::new()
        .name("helios-gpu-open".into())
        .spawn(|| {
            let _step =
                phases::boot().begin(Message::new("gui-boot-gpu", "Opening the graphics device"));
            let gpu = helios_gpu::shared::gpu();
            start::mark("GPU device opened (its thread)");
            gpu
        })
        .map_err(|e| format!("no thread to open the GPU: {e}"))?;
    let focus_reading = read_focus_mode();
    if args.last().is_some_and(|a| a == "--image") {
        return Err("--image takes a FILE".into());
    }
    // The mask display from the start, for pictures and benches.
    let mask_display = helios_gui::mask_display::flag(&args)?;
    let cwd = std::env::current_dir().ok();
    let asked = platform::opens(&args, cwd.as_deref());
    // The last image named, the first workspace (else the current
    // directory).
    let image_file = asked.iter().rev().find_map(|o| match o {
        Open::Image(p) => Some(p.clone()),
        Open::Workspace(_) => None,
    });
    let nodes = node_links(&args)?;
    // One invocation's settings (`--set KEY=VALUE`, the run layer).
    let run_settings = helios_gui::workshops::run_layer(&args)?;
    // The library, chosen explicitly (`platform::resolve_library`):
    // `--vault FILE`, `--library-root DIR`, `HELIOS_LIBRARY_ROOT`, the
    // root remembered, else a library already in the data directory.
    // None found: Helios starts with no library and asks "Where is your
    // library?" first (`shell::library_root`). A root whose library has
    // gone (a disk unplugged) is never replaced by a new, empty one:
    // "Your library is not reachable" opens first instead.
    let resolved = helios_gui::platform::resolve_library(&args)?;
    let mut foreign_root = None;
    let (found_library, unreachable_library) = match resolved {
        helios_gui::platform::Resolved::Found(found) => {
            log::info!(
                target: "helios",
                "library: {} ({:?})",
                found.file.display(),
                found.origin
            );
            (Some(found), None)
        }
        helios_gui::platform::Resolved::Unreachable(u) => {
            log::warn!(
                target: "helios",
                "library not reachable: {} ({:?}, {:?}); nothing is made in its place",
                u.root.display(),
                u.origin,
                u.why
            );
            (None, Some(u))
        }
        helios_gui::platform::Resolved::None => {
            log::info!(target: "helios", "library: none found, the person chooses");
            (None, None)
        }
        helios_gui::platform::Resolved::Foreign { root, origin } => {
            log::warn!(
                target: "helios",
                "library: {} ({origin:?}) holds other files, not a library; nothing is made in it, the person chooses",
                root.display()
            );
            foreign_root = Some(root);
            (None, None)
        }
    };
    let ask_library = found_library.is_none() && unreachable_library.is_none();
    // The root whose library opens, recorded once it has
    // (`platform::record_root`).
    let root_to_record = found_library
        .as_ref()
        .and_then(helios_gui::platform::root_to_record);
    let vault_file = found_library.map(|f| f.file);
    // The import window's choices are kept per library: a file named
    // after the vault's path.
    let import_choices = {
        let library = vault_file
            .as_ref()
            .map(|f| std::path::absolute(f).unwrap_or_else(|_| f.clone()))
            .map_or_else(
                || "default".to_string(),
                |f| {
                    f.to_string_lossy()
                        .chars()
                        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                        .collect::<String>()
                        .trim_matches('-')
                        .to_string()
                },
            );
        helios_gui::shell::config_dir()
            .join("import-choices")
            .join(format!("{library}.json"))
    };
    let workspace = asked
        .iter()
        .find_map(|o| match o {
            Open::Workspace(p) => Some(p.clone()),
            Open::Image(_) => None,
        })
        .or(cwd)
        .and_then(|p| p.canonicalize().ok())
        .ok_or("no workspace directory")?;
    if let Err(e) = helios_gui::shell::remember_workspace(&workspace) {
        warn(&format!("cannot remember the workspace: {e}"));
    }
    let dir = workspace_dir(&workspace);
    // The interface's settings (window place, focus mode, the user's
    // keys) are the user's, beside Helios's other settings.
    let ui_settings = helios_gui::shell::config_dir().join("ui");
    let name = workspace.file_name().map_or_else(
        || workspace.display().to_string(),
        |n| n.to_string_lossy().into(),
    );
    // The workspace's profile, else the Default one; the workspace's
    // saved layout wins over the profile's.
    let profile = std::fs::read_to_string(dir.join("workspace.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["profile"].as_str().map(String::from))
        .unwrap_or_else(|| "default".into());
    start::mark("workspace and settings read");
    let config = helios_gui::shell::config_dir();
    let health_file = vault_file.clone();
    let catalogue_file = vault_file.clone();
    let thumbs_file = vault_file.clone();
    let map_file = vault_file.clone();
    // The windows' commands are served beside the node's, answered by the
    // window once it is open.
    let window_commands = helios_gui::window_commands::Bridge::new();
    // The library, its node, the settings and the plugins are made ready
    // on a thread of their own while the window opens on the boot splash,
    // which shows their steps as they run. The node goes to the end's
    // work as soon as it exists: a window closed during the start still
    // stops it.
    let (node_kept, node_to_stop) = std::sync::mpsc::channel::<NodeKept>();
    // Helios's one bus (`bus-contract`, the default implementation): the
    // application chooses it, egui-pop's points and Helios's (the health
    // report and its reading, the volumes coming and going) declared and
    // listened on it, each part handed it at construction.
    // Its journal and relay are the desktop's fact bus: the typed facts
    // reach named listeners on it, in order.
    let (bus, facts) = journaled_bus();
    let booting = {
        let from = BootFrom {
            hooks: bus.clone(),
            facts,
            library_file: vault_file.clone(),
            root_to_record,
            run_settings,
            image_file,
            workspace: workspace.clone(),
            config: config.clone(),
            window_commands: window_commands.clone(),
            node_kept,
            ending: ending.clone(),
        };
        std::thread::Builder::new()
            .name("helios-boot".into())
            .spawn(move || boot(from))
            .map_err(|e| format!("no thread to start Helios on: {e}"))?
    };
    let earlier = earlier_layout(&workspace, &ui_settings);
    let gpu = gpu_opening
        .join()
        .map_err(|_| "the GPU's opening stopped (a panic)".to_string())?
        .map_err(|e| format!("no GPU to draw with: {e}"))?;
    start::mark("GPU device ready");
    let title = helios_gui::shell::titled(&name);
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(title.clone())
            .with_app_id("helios-gui")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([640.0, 400.0])
            // egui-pop's frame is Helios's by default (its `window.frame`
            // setting gives the system's back, and the window follows).
            .with_decorations(false)
            // The image's own surface on Wayland shows through the
            // interface; the interface itself stays opaque (`clear_color`).
            .with_transparent(helios_gui::display::TRANSPARENT_WINDOW),
        ..Default::default()
    };
    options.wgpu_options.wgpu_setup = helios_gui::shell::wgpu_setup(&gpu);
    options.window_builder = Some(Box::new(|viewport| {
        start::mark("window being created");
        viewport
    }));
    // The work left for after the window: the node stopped (its last
    // flush, the library closed) against its deadline, whether or not the
    // shell asked it to quit (an error ending eframe). Run as eframe
    // returns, or by the watch should eframe not return (`quit`).
    let after_window = {
        let ending = ending.clone();
        let args = args.clone();
        quit::AfterClose::new(move || {
            // The start's work hands the node over once it is open (none
            // without a library): a window closed during the start waits
            // for it here.
            // At most BOOT_HANDOVER: past it, the node is not stopped
            // (the library is left open, and checks itself at its next
            // opening; the session is not marked clean).
            let kept = match node_to_stop.recv_timeout(BOOT_HANDOVER) {
                Ok(kept) => kept,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => None,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    warn(&format!(
                        "quit: the start's work did not hand the library over within {} s; \
                         the process ends with it open",
                        BOOT_HANDOVER.as_secs()
                    ));
                    None
                }
            };
            let mut finisher = quit::Finisher::default();
            if let Some((node, advertised)) = kept {
                // No client finds the node any more once it stops.
                drop(advertised);
                if QUIT_NOW.load(Ordering::SeqCst) {
                    // "Quit now": what the node still does is left.
                    quit::mark("node left (quit now)");
                    drop(node);
                } else {
                    // Its listeners' declared deadlines, under a ceiling.
                    let deadline = node.link().stop_deadline();
                    finisher.spawn("node stopped", deadline, move || node.stop());
                }
            }
            for left in finisher.finish() {
                warn(&format!("quit: {left} was left unfinished"));
            }
            ending.finish();
            // A reset was confirmed: the library is closed now, its plan
            // runs before Helios starts again (on its first-run setup).
            if let Some((plan, forget_accounts)) = PENDING_RESET.take_with_accounts() {
                let report = helios_node_core::reset::run(&plan);
                if let Some((path, why)) = &report.failed {
                    warn(&format!("reset: stopped at {}: {why}", path.display()));
                }
                // Asked with the reset: the keyring's Helios entries.
                if forget_accounts
                    && let Err(e) = helios_gui::forget::forget(&helios_gui::forget::SystemKeyring)
                {
                    warn(&format!("reset: the accounts: {e}"));
                }
            }
            // A restart was asked (a catalogue restore, a reset, a library
            // chosen): the next Helios, told so, waits for this one to let
            // go of the instance socket.
            if RESTART.load(Ordering::Relaxed) {
                // A library root chosen: started on the root remembered,
                // not on the one the launch named.
                let on_remembered = RESTART_ON_REMEMBERED.load(Ordering::Relaxed);
                let again = if on_remembered {
                    helios_gui::platform::without_library_source(&args)
                } else {
                    args.clone()
                };
                let started = std::env::current_exe().and_then(|exe| {
                    let mut c = std::process::Command::new(exe);
                    c.args(&again).env(RESTARTED, "1");
                    if on_remembered {
                        c.env_remove(helios_gui::platform::ENV_LIBRARY_ROOT);
                    }
                    c.spawn()
                });
                if let Err(e) = started {
                    warn(&format!("restart: {e}"));
                }
            }
        })
    };
    let watched = after_window.clone();
    let watched_ending = ending.clone();
    let window_settings = ui_settings.clone();
    let ran = helios_gui::shell::open_window("helios-gui", options, Some(&window_settings), move |cc| {
        start::mark("window open on the boot splash");
        let _ = WINDOW.set(cc.egui_ctx.clone());
        let render_state = cc.wgpu_render_state.clone();
        // The shell, once the start's work is done: built on the
        // interface's thread, in the frame after the splash drew that work
        // done.
        let make = move |booted: Booted, boot: splash::Boot, ctx: &egui::Context| -> App {
            let Booted {
                library,
                no_library,
                volume_watch,
                import_watch,
                mut persist,
                library_reading,
                node_settings,
                layer_events,
                settings,
                preparing,
                plugins,
                node_link,
                node_client,
                interface,
            } = booted;
            let queue_when_empty = helios_gui::queue::when_empty(settings.config());
            // The experimental features, read once: on, their panels are
            // declared (and their commands registered) for the whole
            // session.
            let experimental = helios_gui::Experimental {
                workshops: helios_gui::workshops::enabled(settings.config()),
            };
            let mut builder = Shell::builder(helios_panels_with(experimental), Some(ui_settings))
                .bus(bus.clone())
                .workspace(&workspace)
                .on_exit(move |app| save_workspace(&dir, app))
                .desktop(instance)
                // The desktop speaks the system's language by default.
                .system_language()
                .system_focus(focus_mode(&focus_reading))
                .plugins(&plugins);
            // A darkroom left on an image the library no longer has is
            // not restored.
            if let Some(library) = library.clone() {
                builder = builder.images(Arc::new(move |id: &str| library.image_present(id)));
            }
            start::mark("shell declared (commands, themes, translations)");
            let mut shell = match builder.build_in_window(ctx) {
                Ok(shell) => shell,
                Err(e) => {
                    // One egui-pop application per bus: a second on
                    // Helios's would find its points taken.
                    log::error!(target: "helios", "{e}");
                    eprintln!("helios-gui: {e}");
                    std::process::exit(1);
                }
            };
            start::mark("application built (plugins, fonts)");
            // The library's thumbnail cache, beside its catalogue.
            let _ = THUMB_CACHE.set(
                thumbs_file
                    .as_ref()
                    .filter(|_| library.is_some())
                    .and_then(|file| {
                        let limit = helios_gui::thumbnails::cache_limit(&settings);
                        helios_gui::thumbnails::open_cache(file, limit)
                            .map_err(|e| warn(&e))
                            .ok()
                    }),
            );
            // The cache's limit follows its setting (`thumbs.budget`).
            if let Some(cache) = THUMB_CACHE.get().cloned().flatten() {
                shell.set_thumb_cache(cache);
            }
            // The grids' thumbnail textures, within their budget.
            let texture_budget = helios_gui::thumb_textures::budget(&settings);
            // The Settings app writes them back: the person's and the
            // library's layers through the node, the machine's to its file.
            let settings_dir = config.clone();
            window_commands.attach(&mut shell, ctx);
            if let Some(link) = node_link.clone() {
                shell.attach_node(link);
            }
            // Every job of the desktop's (exports, the trash, backups,
            // snapshots…) is mirrored as a promise of the node's: the
            // Activity focus and agents see them. Adopted last, below.
            let job_promises = persist.as_ref().map(|p| p.library().mirror_jobs(&shell.jobs()));
            // The node runs the backups (its jobs): they go on when the
            // window that started them closes.
            let backups = persist.as_ref().zip(node_link.as_ref()).map(|(p, link)| {
                p.library()
                    .backups(shell.jobs(), helios_storage::system(), |e| warn(&e))
                    .adopted_by(link)
            });
                        shell.library_mut().set_texture_budget(texture_budget);
            // The render cache's budget (`system.cache.budget` / `share`).
            helios_gui::caches::apply_settings(&shell, &settings);
            // Helios's settings kept through the node, followed live: a
            // layer another client changes reaches the Settings window.
            helios_gui::config::install(
                shell.app().handle(),
                settings.clone(),
                node_settings
                    .clone()
                    .map(|n| Arc::new(n) as Arc<dyn helios_gui::config::NodeLayers>),
                &settings_dir,
            );
            // The node's layers, followed for Helios's settings and the
            // plugins' alike.
            if let Some(heard) = layer_events {
                helios_gui::config::follow(shell.app().handle(), heard);
            }
            // The plugins' own settings, handed to each as it starts and
            // again when they change (`plugins.values`).
            helios_gui::config::connect_plugins(shell.app().handle(), &plugins);
            if let Some(rs) = render_state.as_ref() {
                shell.attach_gpu(rs);
            }
            start::mark("GPU attached to the viewport");
            shell.set_title(&name);
            // The first run asks "Coming from darktable?" (once).
            shell.offer_pointer_choice();
            // Tips come by themselves in the window, never in tests.
            shell.tips_by_themselves(true);
            shell.set_queue_when_empty(queue_when_empty);
            // The import window's cards, from the node's volume watch.
            shell.follow_volumes(volume_watch.clone());
            // The volumes and where each photo is: present, offline or
            // missing, scanned in full at start and once a day, a volume
            // that comes or goes alone, a photo folder when its files
            // change (watched, the unwatched ones hourly).
            if let Some(library) = library.clone() {
                let scanner = library.scan_volumes(
                    helios_storage::system(),
                    helios_storage::node(),
                    helios_storage::scan::Pace::default(),
                    |outcome| match outcome {
                        Ok(report) => log::debug!("volumes scanned: {report:?}"),
                        Err(e) => log::warn!("volumes: the scan failed: {e}"),
                    },
                );
                // A volume plugged in or gone is scanned inside its
                // event, before the listeners that read the locations.
                if let Err(e) = helios_gui::node_volumes::listen_scan(&*bus, scanner) {
                    log::error!("{}: {e}", helios_gui::node_volumes::SCAN);
                }
                // The strategy's "when a backup disk is plugged in": what
                // is short goes to it, once scanned.
                if let Some(backups) = &backups {
                    backups.follow(&*bus);
                }
                // The Storage page, and the volumes offline photos name.
                let marker = library
                    .folder()
                    .ok()
                    .flatten()
                    .map_or_else(|| "helios".to_string(), |p| p.display().to_string());
                if let Some(p) = &persist {
                    shell.set_storage(Arc::new(helios_gui::shell::NodeStorage::new(
                        p.node(),
                        helios_storage::system(),
                        marker,
                    )));
                }
            }
            // The import accounts, kept in the vault (public facts only).
            let mut health_accounts = None;
            if let Some(library) = library.clone() {
                // Secrets and tokens in the system keyring (Windows has no
                // keyring support yet: kept for the session only); `oauth`
                // steps through the browser sign-in.
                let secrets: Arc<dyn helios_connect::account::Secrets> = if cfg!(windows) {
                    Arc::new(helios_connect::account::MemorySecrets::default())
                } else {
                    Arc::new(helios_connect::keyring::SystemSecrets)
                };
                // The person's own OAuth clients (Settings > Accounts) are
                // kept in the same keyring.
                let web: Arc<dyn helios_connect::connect::WebSteps> = Arc::new(
                    helios_connect::oauth::OAuth::system().with_own_in(secrets.clone()),
                );
                shell.set_import_sign_in(web.clone());
                let book: Arc<dyn helios_connect::account::AccountBook> = library.accounts();
                // A plugin's health check tries its connector's accounts.
                health_accounts = Some(health_accounts_of(book.clone(), secrets.clone(), web));
                shell.set_import_accounts(book, secrets);
            }
            // What the vault holds, for its "in your Library" prefilter.
            if let Some(p) = &persist {
                shell.set_import_known(helios_gui::import_scan::known_of(p.node().clone()));
                // The library's conflicts and the linked nodes' decisions in
                // the Decisions panel.
                shell.set_decision_node(p.node().clone());
                // An offline folder's photos, as the image map recorded
                // them, with the thumbnails the library's cache has.
                shell.set_import_recorded(helios_gui::import_scan::recorded_of(p.node().clone()));
            }
            // The imports recorded, listed in the window to run again.
            if let Some(p) = &persist {
                shell.set_import_history(helios_gui::shell::import_history_of(p.node().clone()));
                shell.set_photo_history(helios_gui::shell::photo_history::reader_of(
                    p.node().clone(),
                ));
            }
            if let Some(cache) = THUMB_CACHE.get().cloned().flatten() {
                shell.set_import_thumbnail_cache(cache);
            }
            // The cameras' photos from Wikimedia Commons, kept in the user
            // cache folder, fetched off the interface thread.
            if let Some(root) = helios_cache::user_cache_dir() {
                use helios_connect::camera_photo::{CameraPhotos, Commons};
                shell.set_camera_photos(CameraPhotos::new(
                    Some(root.join("camera-photos")),
                    std::sync::Arc::new(Commons::new()),
                ));
            }
            // The cards' glances on disk, in the user cache folder: a card
            // plugged in again shows its previews without a read. Its
            // folder is listed off the interface thread.
            if let Some(root) = helios_cache::user_cache_dir() {
                let spawned = std::thread::Builder::new()
                    .name("helios-glance-disk".into())
                    .spawn(move || {
                        let glances = helios_gui::import_scan::GlanceCache::global();
                        if let Err(e) = glances.open_disk(&root) {
                            log::warn!("import previews on disk: {}: {e}", root.display());
                        }
                    });
                if let Err(e) = spawned {
                    log::warn!("import previews on disk: no thread: {e}");
                }
            }
            // The image map: what the import window's sources list is
            // recorded, Helios's own folders never.
            if let Some(library) = library.clone() {
                let settings = helios_gui::image_map::settings(settings.config());
                let mut helios = vec![helios_gui::shell::config_dir()];
                helios.extend(helios_gui::platform::data_dir_with(|k| {
                    std::env::var(k).ok()
                }));
                helios.extend(map_file.as_ref().and_then(|f| {
                    std::path::absolute(f)
                        .ok()?
                        .parent()
                        .map(|d| d.join(".helios"))
                }));
                // The library's caches (fetched originals among them).
                helios.extend(
                    map_file
                        .as_ref()
                        .and_then(|f| std::path::absolute(f).ok())
                        .map(|f| helios_cache::library_cache_dir(&f)),
                );
                shell.set_import_map(Arc::new(
                    library.map_recorder(settings.clone(), helios.clone()),
                ));
                // The map's job: the import window's cells in view first,
                // then each volume plugged in.
                let feed = helios_library::map_job::Feed::default();
                shell.set_map_feed(feed.clone());
                // A scan asked for: a volume by its id, or every volume
                // `system.map.record` allows.
                let scan = feed.clone();
                if let Err(e) = shell.register(
                    helios_shell::commands::CommandSpec::new(
                        "library.map.scanNow",
                        "Scan a volume for the image map now (`volume`, its id; none: every volume the settings allow)",
                        "Library",
                    ),
                    move |args, _| {
                        let volume = args
                            .get("volume")
                            .and_then(serde_json::Value::as_str)
                            .map(|v| helios_vault::storage::VolumeId(v.into()));
                        scan.scan_now(volume);
                        Ok(serde_json::json!({ "asked": true }))
                    },
                ) {
                    log::warn!("library.map.scanNow: {e}");
                }
                let plugged = feed.clone();
                let listened = helios_gui::node_volumes::listen_mounted(
                    &*bus,
                    helios_gui::node_volumes::MAP,
                    "helios.map",
                    move |m| {
                        if !m.at_start {
                            plugged.plugged(m.id.clone());
                        }
                    },
                );
                if let Err(e) = listened {
                    log::error!("{}: {e}", helios_gui::node_volumes::MAP);
                }
                // The map's job and the thumbnail re-check run on the
                // node's vault, as its jobs: the node stops them before
                // the vault closes.
                let thumbs = THUMB_CACHE.get().cloned().flatten().map(|cache| {
                    let listed = cache.clone();
                    let before: Box<dyn FnOnce() + Send> = Box::new(move || {
                        listed.list();
                    });
                    let cache: Box<dyn helios_library::thumb_check::Thumbs> = Box::new(cache);
                    (cache, before)
                });
                backfill_captures(library.clone(), shell.jobs());
                let map = library.start_image_map(
                    shell.jobs(),
                    settings,
                    helios,
                    feed,
                    thumbs,
                );
                if let Some(link) = &node_link {
                    link.adopt(map);
                }
            }
            // The health check (Help > Health check): Helios's checks
            // over this machine's volumes and the vault, a while after
            // start, daily and when a volume comes or goes.
            // The node keeps its schedule (its job), with or without a
            // window; the shell shows the same runner's findings.
            let (cards, settings) = (shell.waiting_cards(), shell.app().handle().store());
            let runner = health_runner(
                bus.clone(),
                library.clone(),
                health_file.clone(),
                cards,
                settings,
                plugins.clone(),
                health_accounts.as_ref(),
            );
            runner.report_to(shell.jobs());
            // What this node says it is, in `nodes.hello` (`status`).
            helios_node_core::status::set_kind(helios_node_core::status::Kind::Desktop);
            helios_node_core::status::follow_jobs(shell.jobs());
            if let Some(link) = &node_link {
                helios_gui::node_jobs::Health::adopted_by(
                    runner.clone(),
                    link,
                    std::time::Duration::from_secs(10),
                );
            }
            shell.set_health(runner);
            // The plugins' consent dialog and commands (Settings > Plugins).
            shell.set_plugins(plugins.clone());
            shell.remember_import_sources_in(
                helios_gui::shell::config_dir().join("import-sources.json"),
            );
            shell.remember_import_choices_in(import_choices);
            // The import profiles: one of the person's documents the node
            // keeps, the one its `import.profiles.*` commands read.
            if let Some(kept) = node_settings.clone() {
                let write = kept.clone();
                let doc = helios_node_core::import_profiles::DOCUMENT;
                // Written off the interface's thread, as the sources are.
                shell.keep_import_profiles_with(
                    Box::new(move || kept.read(doc)),
                    helios_gui::shell::write_import_sources_in_background(move |text| {
                        write.write(doc, text)
                    }),
                );
            }
            // The import window's saved sources, with their own choices:
            // one of the person's documents the node keeps.
            if let Some(kept) = node_settings.clone() {
                let (write, again) = (kept.clone(), kept.clone());
                let doc = helios_gui::shell::IMPORT_SOURCES;
                // Written off the interface's thread: a pass never waits
                // on the node.
                shell.keep_import_sources_with(
                    Box::new(move || kept.read(doc)),
                    helios_gui::shell::write_import_sources_in_background(move |text| {
                        write.write(doc, text)
                    }),
                );
                // Changed by another client: read again, so automatic
                // imports follow it.
                shell.follow_import_sources(move || again.read(doc));
            }
            if let Err(e) = shell.use_profile(&profile) {
                shell.notes.push(format!("profile {profile}: {e}"));
            }
            start::mark("profile applied");
            // The workspace's layout wins over the profile's: egui-pop's
            // document is loaded again (or an earlier Helios's, once).
            if let Some(saved) = earlier {
                shell.set_layout(saved);
            } else if let Err(e) = shell.load_layout() {
                shell.notes.push(format!("layout: {e}"));
            }
            start::mark("workspace layout restored");
            for link in nodes {
                if let Err(e) = shell.follow_node(link) {
                    shell.notes.push(e);
                }
            }
            start::mark("node relays started");
            // The workspace's state, edited from here: its keys in the
            // workspace's keymap layer, its library settings.
            if let Err(e) = shell.open_workspace(&config, &workspace) {
                shell.notes.push(format!("workspace: {e}"));
            }
            start::mark("workspace opened (keys, library settings)");
            if let Some(mode) = mask_display
                && let Err(e) = shell.run(
                    helios_gui::mask_display::COMMAND,
                    serde_json::json!({ "mode": mode.name() }),
                    helios_shell::commands::Origin::User,
                )
            {
                shell
                    .notes
                    .push(format!("{}: {e}", helios_gui::mask_display::FLAG));
            }
            if library_reading.is_some() {
                shell.notify_from(
                    helios_gui::notices::Source::System,
                    helios_gui::dialogs::Level::Info,
                    Message::new("gui-library-reading", "Reading the library…"),
                );
            }
            if let Some(p) = &preparing {
                shell.notify(helios_gui::dialogs::Level::Info, opening_notice(&p.path));
            }
            if let Some(p) = &mut persist {
                p.wake_on_changes(ctx.clone());
                // The panels' asks (`library.write`, `stacks.answer`)
                // heard from the first pass on.
                p.listen_asks(&shell);
            }
            if let Some(p) = &persist
                && let Err(e) = library_commands(
                    &mut shell,
                    p,
                    import_watch.as_ref(),
                    backups.as_ref(),
                    &plugins,
                    ctx,
                )
            {
                shell.notes.push(format!("library commands: {e}"));
            }
            if let (Some(p), Some(file)) = (&persist, catalogue_file.clone())
                && let Err(e) = catalogue_commands(&mut shell, p, file, ctx)
            {
                shell.notes.push(format!("catalogue commands: {e}"));
            }
            if let Err(e) = reset_commands(
                &mut shell,
                persist.as_ref(),
                library.clone(),
                catalogue_file.clone(),
                ctx,
            ) {
                shell.notes.push(format!("reset commands: {e}"));
            }
            {
                // "Where is your library?" and "Switch library…": the
                // root remembered, then Helios starts again on it.
                let egui = ctx.clone();
                shell.set_library_root(
                    helios_gui::shell::LibraryRootHost {
                        config: helios_gui::shell::config_dir(),
                        restart: Arc::new(move |on| {
                            RESTART_ON_REMEMBERED.store(
                                on == helios_gui::shell::RestartOn::Remembered,
                                Ordering::Relaxed,
                            );
                            RESTART.store(true, Ordering::Relaxed);
                            QUIT_ASKED.store(true, Ordering::SeqCst);
                            egui.request_repaint();
                        }),
                    },
                    ask_library,
                );
                if let Some(u) = unreachable_library.clone() {
                    shell.set_library_unreachable(u);
                }
                if let Some(root) = foreign_root.clone() {
                    shell.set_library_foreign(root);
                }
            }
            if let Err(e) = helios_gui::caches::register(&mut shell) {
                shell.notes.push(format!("cache commands: {e}"));
            }
            if let Err(e) = helios_gui::plugin_refusals::register(&mut shell) {
                shell.notes.push(format!("plugin refusal command: {e}"));
            }
            let calibration_node = persist.as_ref().map(|p| p.node().clone());
            let library_history = shell.library_history();
            if let Err(e) = helios_gui::library_vfolders::register(
                &mut shell,
                calibration_node.clone(),
                library_history.clone(),
            ) {
                shell.notes.push(format!("virtual folder commands: {e}"));
            }
            if let Err(e) =
                helios_gui::calibrate::register(&mut shell, calibration_node, library_history)
            {
                shell.notes.push(format!("calibration commands: {e}"));
            }
            // Without a library (no `--vault`), nothing registers the
            // import the shell hands over: its imports say so instead.
            if let Some(e) = &no_library {
                shell.notify_from(
                    helios_gui::notices::Source::System,
                    helios_gui::dialogs::Level::Error,
                    Message::new(
                        "gui-library-cannot-open",
                        "The library cannot be opened: { $error }",
                    )
                    .with("error", e.clone()),
                );
            }
            if !shell.has_command(helios_gui::shell::IMPORT_COMMAND) {
                shell.set_no_library(no_library.clone());
            }
            // Workshop runs (experimental) over the library's photos, on
            // the viewport's engine, each one library step.
            if let Some(p) = &persist {
                let runner = Arc::new(helios_gui::workshop_run::Runner::new(
                    p.node().clone(),
                    shell.viewport().engine().clone(),
                    shell.jobs(),
                    shell.library_history(),
                ));
                let reviewer = runner.clone();
                shell.set_workshop_runner(Arc::new(move |ask, dry| {
                    if dry {
                        runner.plan(&ask)
                    } else {
                        runner.start(ask)
                    }
                }));
                shell.set_workshop_reviewer(Arc::new(move |args, who, ask| {
                    reviewer.review(args, who, ask)
                }));
            }
            // The node runs the exports (its jobs): they go on when the
            // window that started them closes.
            let exporter = persist.as_ref().zip(node_link.as_ref()).map(|(p, link)| {
                let ctx = ctx.clone();
                // On the viewport's engine: one render cache and one
                // budget for the desktop, so exporting the image open does
                // not compute again what the darkroom holds.
                helios_gui::export::Exporter::new(
                    p.node().clone(),
                    shell.jobs(),
                    shell.export_sink(),
                    move || ctx.request_repaint(),
                    shell.viewport().engine().clone(),
                )
                .adopted_by(link)
            });
            // Last: the node's stop waits for the jobs above first, so
            // their ends reach their promises.
            if let (Some(mirror), Some(link)) = (job_promises, node_link.as_ref()) {
                link.adopt(mirror);
            }
            let export_refused = std::sync::mpsc::channel();
            // The exports asked for, heard in the pass they are asked in:
            // planned over the library through the node on a thread of
            // their own and run as jobs. The listener does not keep the
            // exporter alive: it ends with the application.
            if let Some(exporter) = &exporter {
                let (exporter, refused) = (Arc::downgrade(exporter), export_refused.0.clone());
                let listened = helios_gui::export_start::listen_local(
                    &*shell.app().handle().bus(),
                    move |asked| {
                        let exporter = exporter
                            .upgrade()
                            .ok_or(helios_gui::export_start::NO_LIBRARY)?;
                        let refused = refused.clone();
                        exporter.start(asked.bundle.clone(), asked.ask.clone(), move |e| {
                            drop(refused.send(e));
                        });
                        Ok(())
                    },
                );
                if let Err(e) = listened {
                    log::error!("{}: {e}", helios_gui::export_start::START);
                }
            }
            // The workspace's network changed: the image shown follows
            // it after the shell's pass (the host holds the image).
            let network_changed = std::rc::Rc::new(std::cell::Cell::new(false));
            {
                let changed = network_changed.clone();
                if let Err(e) = shell.listen_network(move || changed.set(true)) {
                    log::error!("{}: {e}", helios_gui::workspace_applied::NETWORK);
                }
            }
            let warm_book = helios_gui::warm::Book::default();
            if let Some(persist) = &persist {
                shell.set_agent_search(helios_gui::persist::search_ids(persist.reader()));
                warm_book.set_render(
                    shell.image_states().clone(),
                    shell.render_engine(),
                    persist.reader(),
                );
            }
            let warmer = helios_node_core::warm::Warmer::start(
                shell.image_states().clone(),
                warm_book.recipe(),
            );
            // The GUI's client of the node: detached by the quit's end
            // turn (`helios.quit.client`), after the host's steps.
            if let Some(client) = node_client {
                shell.attach_client(client);
            }
            last_quit(&mut shell);
            let mut app = App {
                photos: helios_node_core::warm::Lifecycle::default(),
                warm_book,
                warmer,
                in_darkroom: false,
                opening: None,
                _exporter: exporter,
                network_changed,
                export_refused,
                persist,
                _persist_dropped: quit::MarkOnDrop("vault link dropped"),
                shell,
                _shell_dropped: quit::MarkOnDrop("shell dropped"),
                shown: None,
                frames: start::Frames::default(),
                library_reading,
                preparing: preparing.into_iter().collect(),
                fetching: None,
                compare_originals: None,
                #[cfg(target_os = "macos")]
                menu_bar: helios_gui::macos::MenuBar::new(),
                boot,
                end: None,
            end_steps: Vec::new(),
                node_end: None,
                shell_exited: false,
                _rest_dropped: quit::MarkOnDrop(
                    "images, library readers and exporter dropped",
                ),
            };
            // Back where the workspace was left: the image named on the
            // command line (being made ready, the darkroom on it once it
            // is) wins over the darkroom restored.
            if app.preparing.is_empty() {
                app.restore_darkroom();
            }
            start::mark("application ready");
            drop(interface);
            app
        };
        let starting = splash::Starting::new(phases::boot().clone(), booting, make);
        // eframe let go of the application: the quit's work is done
        // but for the node's stop; past the grace, it goes on without
        // eframe, whose window would stay up until an event came.
        Box::new(quit::Released::new(Window(starting), move || {
            // The end splash saw the node stop: little is left to wait for.
            let grace = if ENDED.load(Ordering::SeqCst) {
                quit::GRACE_AFTER_SPLASH
            } else {
                quit::GRACE
            };
            watched.watch(grace, move || {
                quit::mark("eframe did not return: the process ends");
                watched_ending.mark_session();
                std::process::exit(0);
            });
        }))
    })
    .map_err(|e| e.to_string());
    quit::mark("window closed (eframe returned)");
    after_window.run();
    ran
}

/// The node, and its endpoint advertised to the CLI and agents, kept for
/// the end's work: stopped after the window.
type NodeKept = Option<(LocalNode, Option<helios_node_core::endpoint::Advertised>)>;

/// What the start's work, off the window's thread, is given.
struct BootFrom {
    /// Helios's one bus, where the volume watch passes its events.
    hooks: Arc<dyn egui_pop::api::bus::bus_contract::Bus>,
    /// The desktop's fact bus, the journal of `hooks`.
    facts: Arc<helios_core::Bus>,
    /// `--vault FILE`, else the default library.
    library_file: Option<PathBuf>,
    /// The library's root, recorded once its library opened
    /// (`platform::record_root`): a library was there.
    root_to_record: Option<PathBuf>,
    /// One invocation's settings (`--set KEY=VALUE`).
    run_settings: Vec<(String, String)>,
    /// The image named on the command line.
    image_file: Option<PathBuf>,
    workspace: PathBuf,
    /// Helios's settings folder.
    config: PathBuf,
    window_commands: helios_gui::window_commands::Bridge,
    /// Where the node goes for the end's work.
    node_kept: std::sync::mpsc::Sender<NodeKept>,
    /// The system's requests to end: told whether the library is closed.
    ending: Arc<helios_gui::ending::Ending>,
}

/// What the start's work hands the window: the library opened by its
/// node, the settings resolved, the plugins read.
struct Booted {
    library: Option<Library>,
    /// Why the library could not be opened.
    no_library: Option<String>,
    volume_watch: helios_gui::node_volumes::VolumeWatch,
    import_watch: Option<helios_node_core::import_promise::Watch>,
    persist: Option<Persist>,
    library_reading: Option<LibraryReading>,
    node_settings:
        Option<helios_node_core::settings::NodeSettings<helios_vault_sqlite::SqliteStore>>,
    /// The layers the node said changed, for the settings kept in them
    /// (`config::listen_layers`, `config::follow`).
    layer_events: Option<std::sync::mpsc::Receiver<String>>,
    settings: helios_gui::config::Settings,
    preparing: Option<Preparing>,
    plugins: Arc<helios_plugin::Broker>,
    node_link: Option<helios_node_core::node::Link>,
    node_client: Option<helios_node_core::node::Client>,
    /// "Building the interface", begun: done once the shell is.
    interface: phases::Running,
}

/// The application's bus (`bus-contract`, egui-pop's hook kernel) with
/// a desktop fact bus (`helios_gui::bus`) as its journal and relay
/// (`helios_core::BusJournal`): the typed fact kinds of
/// `helios_gui::FACTS` are its journaled event points, declared once the
/// kernel holds the journal. The kernel and the fact bus.
fn journaled_bus() -> (
    Arc<dyn egui_pop::api::bus::bus_contract::Bus>,
    Arc<helios_core::Bus>,
) {
    use egui_pop::api::bus::egui_pop_hooks::Kernel;
    let facts = helios_gui::bus();
    let (kernel, journal) = helios_core::BusJournal::attach(
        facts.clone(),
        |j| Kernel::new().with_journal(j.clone()).with_relay(j),
        Kernel::declaration,
    );
    for refused in journal.declare(&*kernel, helios_gui::FACTS.iter().copied()) {
        log::error!(target: "helios", "bus: {refused}");
    }
    // A followed node's jobs come by its job relay (`relay`), named as
    // the node's; its facts link leaves them out.
    journal.refuse_ingest(helios_core::jobs::FACTS.iter().map(|d| d.kind));
    (kernel, facts)
}

/// The start's work, off the window's thread (the boot splash shows its
/// steps): the library opened by the desktop's node, its endpoint
/// advertised, the settings resolved, the image named made ready, the
/// plugins read.
fn boot(from: BootFrom) -> Booted {
    let BootFrom {
        hooks,
        facts,
        library_file,
        root_to_record,
        run_settings,
        image_file,
        workspace,
        config,
        window_commands,
        node_kept,
        ending,
    } = from;
    let bus = facts;
    // A library that cannot be opened leaves Helios without one: the
    // reason is said, and imports refuse with it. The local node owns the
    // library (docs/design/node-client-split.md, choice A): it saves it
    // on its own schedule and closes it when it stops; the window is its
    // client, linked to it by `Persist`.
    // From here until the node closes it, the library is open: a process
    // ended in between leaves the session marked as not ended cleanly.
    if library_file.is_some() {
        ending.library(Box::new(|| false));
    }
    let (node, no_library) = match library_file
        .as_deref()
        .map(helios_gui::platform::open_library)
    {
        Some(Ok(store)) => {
            if let Some(root) = &root_to_record
                && let Err(e) =
                    helios_gui::platform::record_root(&helios_gui::shell::config_dir(), root)
            {
                warn(&format!("the library's root not recorded: {e}"));
            }
            (
                Some(LocalNode::open(
                    store,
                    bus.clone(),
                    helios_gui::node::FLUSH_EVERY,
                )),
                None,
            )
        }
        Some(Err(e)) => {
            warn(&format!("the library: {e}"));
            (None, Some(e))
        }
        None => (None, None),
    };
    // The node's stop is a request on the application's bus
    // (`helios.node.quit`): its jobs and the library's close as listeners.
    if let Some(node) = &node {
        node.quit_on(hooks.clone());
    }
    // The nodes paired with this one, exchanged with on a period
    // (`HELIOS_NODES_PING_S`, 30 s; 0: never), as `helios-node` does:
    // their photos and their thumbnails come in, the Library's cells
    // reloaded as these arrive. The node's quit stops it.
    if let (Some(node), Some(file)) = (&node, library_file.as_deref()) {
        let every = std::env::var("HELIOS_NODES_PING_S")
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(30);
        if every > 0 {
            let file = std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf());
            node.watch_links(
                std::time::Duration::from_secs(every),
                Some(helios_node_core::photo_access::cache::Caches::of(&file).node_thumbs()),
                helios_node_core::nodes::Watching::default(),
            );
        }
    }
    // The originals fetched from other nodes are kept in the library's
    // caches (the layer's node-link driver), and every read of a photo's
    // bytes asks the node's photo-access layer (`photo.get`).
    let library = node.as_ref().map(|n| match library_file.as_deref() {
        Some(file) => n
            .library()
            .with_caches(file)
            .with_photo_access(file, hooks.clone()),
        None => n.library(),
    });
    // The trees the explorer shows, built once by the node for every
    // view and answered to the CLI and agents too (`trees.get`).
    let library = library.map(helios_node_core::desktop::Library::with_trees);
    // The node watches the machine's cards and disks, with or without a
    // window; without a library, a watch of the desktop's own still lists
    // the cards.
    let volume_watch = node.as_ref().map_or_else(
        || {
            helios_gui::node_volumes::VolumeWatch::start(
                helios_storage::system(),
                bus.clone(),
                hooks.clone(),
                helios_gui::node_volumes::POLL,
            )
        },
        |n| n.watch_volumes(helios_storage::system(), hooks.clone()),
    );
    // The `helios` CLI and `helios-mcp` reach this node instead of
    // starting another: its commands served while it holds the library,
    // its rendezvous file written beside it, removed as Helios ends.
    let advertised = library
        .as_ref()
        .zip(library_file.as_deref())
        .and_then(|(library, file)| {
            let instance = format!("desktop-{}", std::process::id());
            let service = library
                .service(&instance)
                .with_windows(Arc::new(window_commands));
            match helios_node_core::endpoint::advertise(file, Arc::new(service), &instance) {
                Ok(Some(advertised)) => Some(advertised),
                Ok(None) => {
                    warn("the library: another Helios node holds it; the CLI and agents reach that one");
                    None
                }
                Err(e) => {
                    warn(&format!("the library's command endpoint: {e}"));
                    None
                }
            }
        });
    // The node's promises answer the desktop's imports by rule; what the
    // desktop keeps of each (its undo step, its panels) is heard through
    // the node's import watch (`library_commands`).
    let import_watch = node.as_ref().map(LocalNode::import_watch);
    let node_settings = node.as_ref().map(LocalNode::settings);
    // The GUI connects to the node as it starts, and disconnects as it
    // ends (`on_exit`); the shell asks the node to quit.
    let node_link = node.as_ref().map(LocalNode::link);
    match &node_link {
        Some(link) => {
            let link = link.clone();
            ending.library(Box::new(move || link.closed()));
        }
        None => ending.no_library(),
    }
    let node_client = node.as_ref().map(LocalNode::connect);
    let _ = node_kept.send(node.map(|n| (n, advertised)));
    let persist = library.clone().map(Persist::on_library);
    start::mark("library opened (and migrated)");
    // Workshop sessions a former run left unkept are dropped (C6), through
    // the node on a thread of its own: the window does not wait for it.
    if let Some(node) = persist.as_ref().map(|p| p.node().clone()) {
        let dropping = std::thread::Builder::new()
            .name("helios-unkept-sessions".into())
            .spawn(move || {
                if let Err(e) = helios_gui::persist::drop_unkept_sessions(&node) {
                    log::warn!(target: "helios", "the workshop sessions: {e}");
                }
            });
        if let Err(e) = dropping {
            warn(&format!("the workshop sessions: {e}"));
        }
    }
    // The library is read while the shell is built.
    let library_reading = persist.as_ref().map(|p| read_library(p.reader()));
    // Heard from before they are read: a layer another client of the
    // node changes from now on is read again (`config::follow`), heard by
    // a named listener of the application's bus.
    let layer_events = persist.as_ref().and_then(|_| {
        helios_gui::config::listen_layers(&*hooks)
            .inspect_err(|e| warn(&format!("the settings' layers are not followed: {e}")))
            .ok()
    });
    // Helios's settings, resolved once from their layers: the machine's
    // file, the library's and the person's layers the node keeps (as
    // `helios-node --vault` does), `--set`. Every part reads them from
    // here; what does not read is left out and logged.
    let settings = {
        let (sources, problems) = helios_gui::config::read(
            &config,
            &|name| node_settings.as_ref().map_or(Ok(None), |n| n.read(name)),
            library
                .as_ref()
                .and(library_file.as_deref())
                .and_then(helios_gui::config::project_layer),
            &run_settings,
        );
        let settings = helios_gui::config::Settings::resolve(&sources);
        for p in problems.iter().chain(settings.problems()) {
            log::warn!(target: "helios", "the settings: {p}");
        }
        settings
    };
    // The workspace as it stands: its template's network, as edited.
    let bundle = match helios_template::workspace::Files::new(&config, &workspace).load() {
        Ok(state) => state.bundle,
        Err(e) => {
            warn(&format!("the workspace: {e}"));
            helios_template::workspace::blank()
        }
    };
    start::mark("workspace read");
    // The image asked for is made ready while the shell is built.
    let preparing = image_file.map(|path| prepare(path, bundle, library.clone()));
    let plugins = read_plugins(node_settings.clone());
    let interface =
        phases::boot().begin(Message::new("gui-boot-interface", "Building the interface"));
    Booted {
        library,
        no_library,
        volume_watch,
        import_watch,
        persist,
        library_reading,
        node_settings,
        layer_events,
        settings,
        preparing,
        plugins,
        node_link,
        node_client,
        interface,
    }
}

/// The plugins installed (built-in, the ones Helios ships beside its
/// executable, the user's), read before anything of them runs: their
/// importers are File > Import from's entries. The capabilities the
/// person allowed are kept in their settings layer through the node.
fn read_plugins(
    node_settings: Option<
        helios_node_core::settings::NodeSettings<helios_vault_sqlite::SqliteStore>,
    >,
) -> Arc<helios_plugin::Broker> {
    let _step = phases::boot().begin(Message::new("gui-boot-plugins", "Reading the plugins"));
    let mut broker = helios_plugin::Broker::new(helios_plugin::Policy::default());
    let mut dirs = helios_plugin::default_dirs(None);
    if let (Some(root), Some(programs)) = (
        helios_plugin::bundled::default_root(),
        helios_plugin::bundled::programs_dir(),
    ) {
        match helios_plugin::bundled::add_to(&mut dirs, &root, &programs) {
            Ok(added) => {
                for name in added.without_program {
                    log::info!(
                        "the {name} plugin is not offered: its program is not beside Helios in {}",
                        programs.display()
                    );
                }
            }
            Err(e) => warn(&format!(
                "the plugins Helios ships could not be written to {}: {e}",
                root.display()
            )),
        }
    }
    broker.discover(&dirs);
    for r in broker.rejected() {
        warn(&format!(
            "plugin {} refused: {}",
            r.dir.display(),
            r.problems.join("; ")
        ));
    }
    // The capabilities the person allowed, kept in their settings
    // layer through the node: given back now, written again each
    // time one is granted or taken back.
    if let Some(layers) = node_settings.clone() {
        let user = helios_node_core::settings::USER;
        match layers.read(user) {
            Ok(text) => broker.load_grants(&helios_plugin::grants::read(
                text.as_deref().unwrap_or_default(),
            )),
            Err(e) => warn(&format!("the plugins' permissions: {e}")),
        }
        broker.on_grants(move |grants| {
            let written = layers
                .read(user)
                .and_then(|text| {
                    helios_plugin::grants::write(text.as_deref().unwrap_or_default(), grants)
                })
                .and_then(|text| layers.write(user, &text));
            if let Err(e) = written {
                log::warn!(target: "helios", "the plugins' permissions not kept: {e}");
            }
        });
    }
    Arc::new(broker)
}

/// The main window's application: the boot splash while the start's
/// work runs off the window's thread, then Helios's.
struct Window(splash::Starting<Booted, App>);

impl eframe::App for Window {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if let Some(app) = self.0.app_mut() {
            app.logic(ctx, frame);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        match self.0.pass(ui) {
            Some(app) => app.ui(ui, frame),
            None => start::trace_frame("boot splash drawn (the start's work)"),
        }
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if let Some(app) = self.0.app_mut() {
            app.raw_input_hook(ctx, raw_input);
        }
    }

    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        self.0.app().map_or_else(
            || helios_gui::display::CLEAR_COLOR.to_normalized_gamma_f32(),
            |app| app.clear_color(visuals),
        )
    }

    fn on_exit(&mut self) {
        if let Some(app) = self.0.app_mut() {
            app.on_exit();
        } else {
            quit::mark("on_exit (during the start)");
        }
    }
}
