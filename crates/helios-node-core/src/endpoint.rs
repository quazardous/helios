//! A node's command endpoint on its vault, and its rendezvous (see
//! `docs/protocol.md`, "Finding a node").
//!
//! [`VaultService`] answers the library's commands ([`crate::library`]),
//! the calibration's ([`crate::calibrate`]), the init steps' ([`crate::init`]) and `library.import` over
//! JSON-RPC 2.0, each checked against its
//! schema, run by the origin its call names and announced on the node's
//! bus ([`CommandRan`]). [`advertise`] serves it on a socket of its own
//! (TCP with a session token where there are no Unix sockets) and writes
//! the vault's rendezvous file under the vault's lock, so the `helios`
//! CLI and `helios-mcp` reach this node instead of starting another. The
//! desktop advertises its embedded node this way while it holds the
//! vault; `helios-node` serves the same commands on its batch endpoint.
//!
//! A desktop adds its windows' commands ([`WindowCommands`]): `commands.list`
//! lists the node's (`scope: "node"`) and a window's (`scope: "window"`)
//! in one list, each saying whether it can run there and why not, and
//! `command.run` runs either by its id, a window's on the window's own
//! thread, refused with its reason where it does not apply. A
//! `command.batch`'s window commands run in one group
//! ([`WindowCommands::group`]): the desktop makes them one undo step.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use helios_core::jobs::Jobs;
use helios_core::{Bus, Event};
use helios_inspect::discovery::{self, Lock, Rendezvous};
use helios_inspect::rpc::{self, Call, Error, Service};
use helios_inspect::transport::{Connection, Listen};
use helios_library::import::Report;
use helios_vault::{Changes, Store, Vault};
use serde::Serialize;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, validate};
use crate::{calibrate, cursor, init, library, nodes, promises, reads, workshops};

/// Who publishes the endpoint's events on the bus.
pub const SOURCE: &str = "node";

/// The origin of a call that names none.
pub const CONTROL: &str = "control";

/// A command is run, by whom.
#[derive(Serialize)]
pub struct CommandRan<'a> {
    pub id: &'a str,
    pub origin: &'a str,
}

impl Event for CommandRan<'_> {
    const KIND: &'static str = "helios.control.command";
}

/// A command run refused, by whom, and why: journaled after the refusal,
/// so a refused run is never journaled as run ([`CommandRan`]).
#[derive(Serialize)]
pub struct CommandRefused<'a> {
    pub id: &'a str,
    pub origin: &'a str,
    pub reason: &'a str,
}

impl Event for CommandRefused<'_> {
    const KIND: &'static str = "helios.control.command.refused";
}

/// An import done through the node ended: its report (the files it
/// added, located, whether it was cancelled...).
#[derive(Serialize)]
pub struct Imported<'a> {
    #[serde(flatten)]
    pub report: &'a Report,
}

impl Event for Imported<'_> {
    const KIND: &'static str = "helios.library.imported";
}

/// A command of a desktop window, as that window lists it: its id, label
/// and category as the menus and the palette show them, the schema of its
/// params (an open object when it declares none: its label names its
/// arguments), and whether it applies in the window asked about, with the
/// reason when it does not (its menu entry's greyed tooltip).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct WindowCommand {
    pub id: String,
    pub label: String,
    pub category: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub params: Value,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
    pub enabled: bool,
    #[serde(rename = "disabledReason", skip_serializing_if = "Option::is_none")]
    pub disabled_reason: Option<String>,
}

impl WindowCommand {
    /// Whether every word of `filter` is in its id, label or category.
    pub fn matches(&self, filter: &str) -> bool {
        let hay = format!("{} {} {}", self.id, self.label, self.category).to_lowercase();
        filter
            .split_whitespace()
            .all(|word| hay.contains(&word.to_lowercase()))
    }
}

/// The window a call names when it names none.
pub const MAIN_WINDOW: &str = "main";

/// A desktop's windows' commands, reached from the endpoint's threads:
/// the desktop answers on its interface's thread.
pub trait WindowCommands: Send + Sync {
    /// The commands, evaluated in window `window`'s context.
    ///
    /// # Errors
    /// No such window, or the interface did not answer.
    fn list(&self, window: &str) -> Result<Vec<WindowCommand>, String>;

    /// Runs command `id` in window `window` as `origin` (checked).
    ///
    /// # Errors
    /// An unknown command, one that does not apply there (its reason),
    /// no such window open, or the command's refusal.
    fn run(&self, id: &str, params: Value, origin: &str, window: &str) -> Result<Value, String>;

    /// Opens a group for a command batch run as `origin`: the window
    /// commands run on this thread until the guard drops are one undo
    /// step of the desktop's library. None by default.
    fn group(&self, origin: &str) -> Option<rpc::Group> {
        let _ = origin;
        None
    }
}

/// The commands a [`VaultService`] runs.
pub fn specs() -> Vec<CommandSpec> {
    std::iter::once(library::import_spec())
        .chain(library::specs())
        .chain(cursor::specs())
        .chain(promises::specs())
        .chain(calibrate::specs())
        .chain(init::specs())
        .chain(reads::specs())
        .chain(workshops::specs())
        .chain(nodes::specs())
        .chain(crate::shared::original_specs())
        .chain(crate::photo_access::command::specs())
        .chain(crate::trees::specs())
        .collect()
}

/// Runs command `id` of [`specs`] but the import on `vault`, in the node's
/// process: its params checked against its schema, the run announced on
/// `bus` ([`CommandRan`]) as made by `origin`. The desktop runs its
/// library's and calibration's commands through here, as the CLI and
/// agents reach them over the endpoint. Answers what the vault changed
/// too, for a history to undo.
///
/// # Errors
/// An unknown command, params its schema refuses, or the command's
/// refusal.
pub fn command<S: Store>(
    vault: &Vault<S>,
    bus: &Arc<Bus>,
    id: &str,
    params: &Value,
    origin: &str,
) -> Result<(Value, Changes), String> {
    let Some(spec) = specs().into_iter().find(|s| {
        s.id == id
            && s.id != library::IMPORT
            && s.id != library::AGAIN
            && s.id != crate::shared::THUMBS_FETCH
            && !crate::photo_access::command::handles(s.id.as_str())
            && !crate::trees::handles(s.id.as_str())
            && !cursor::handles(s.id.as_str())
            && !promises::handles(s.id.as_str())
    }) else {
        return Err(format!("no command `{id}` on the vault"));
    };
    let mut checked = params.clone();
    if let Some(fields) = checked.as_object_mut() {
        fields.remove("_meta");
    }
    validate(&spec.params, &checked).map_err(|e| format!("`{id}` refused its params: {e}"))?;
    bus.publish(SOURCE, None, &CommandRan { id, origin });
    run_on(vault, bus, None, id, &checked, origin)
}

/// Runs a library or calibration command whose params are checked, the
/// photos' originals read through `photos`, the node's layer (none: no
/// photo is read).
fn run_on<S: Store>(
    vault: &Vault<S>,
    bus: &Arc<Bus>,
    photos: Option<&crate::photo_access::Service>,
    id: &str,
    params: &Value,
    origin: &str,
) -> Result<(Value, Changes), String> {
    let originals = crate::photo_access::Layer::new(photos, origin);
    if calibrate::handles(id) {
        return calibrate::run_with(Some(vault), &originals, id, params, origin, now())
            .map(|done| (done.answer, done.changes))
            .map_err(|m| m.english);
    }
    if init::handles(id) {
        return init::run(vault, id, params).map(|answer| (answer, Changes::default()));
    }
    if reads::handles(id) {
        return reads::run(vault, id, params).map(|answer| (answer, Changes::default()));
    }
    if workshops::handles(id) {
        return workshops::run(vault, &originals, id, params)
            .map(|answer| (answer, Changes::default()));
    }
    if nodes::handles(id) {
        return nodes::run(vault, id, params).map(|answer| (answer, Changes::default()));
    }
    library::run(vault, bus, id, params, origin).map(|answer| (answer, Changes::default()))
}

/// `answer` with the vault's `changes` in it, when there are any.
fn with_changes(mut answer: Value, changes: &Changes) -> Value {
    if !changes.is_empty()
        && let Some(fields) = answer.as_object_mut()
    {
        fields.insert(
            "changes".into(),
            serde_json::to_value(changes).unwrap_or(Value::Null),
        );
    }
    answer
}

/// The origin `origin` names, as `call` may run it: one of the origins
/// of [`helios_shell::policy`], and never `user` over a connection (who
/// connected decides that, not what the call says).
fn admitted(origin: &str, call: &Call) -> Result<(), Error> {
    let named = helios_shell::policy::origin(origin)
        .map_err(|e| Error::new(rpc::code::ORIGIN_REFUSED, e))?;
    if call.over_connection() {
        helios_shell::policy::over_connection(&named)
            .map_err(|e| Error::new(rpc::code::ORIGIN_REFUSED, e))?;
    }
    Ok(())
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The library's commands on a node's vault, as JSON-RPC 2.0.
pub struct VaultService<S: Store> {
    vault: Arc<Vault<S>>,
    bus: Arc<Bus>,
    jobs: Jobs,
    instance: String,
    windows: Option<Arc<dyn WindowCommands>>,
    cursors: cursor::Cursors,
    promises: Arc<promises::Promises<S>>,
    /// The library's caches, with the thumbnails fetched from other nodes
    /// (`library.thumbs.fetch`), when this node keeps them.
    caches: Option<Arc<crate::photo_access::cache::Caches>>,
    /// The node's photo-access layer (`photo.get`), when it runs one.
    photos: Option<Arc<crate::photo_access::Service>>,
    /// The node's tree service (`trees.*`), when it runs one.
    trees: Option<Arc<crate::trees::Trees>>,
}

impl<S: Store + 'static> VaultService<S> {
    /// The commands on `vault`, its changes and imports announced on
    /// `bus`, its imports run as jobs on `jobs`; `node.hello` names the
    /// node `instance`.
    pub fn new(vault: Arc<Vault<S>>, bus: Arc<Bus>, jobs: Jobs, instance: &str) -> Self {
        Self {
            promises: Arc::new(crate::import_promise::register(
                promises::Promises::new(vault.clone(), jobs.clone()),
                bus.clone(),
            )),
            vault,
            bus,
            jobs,
            instance: instance.into(),
            windows: None,
            cursors: cursor::Cursors::default(),
            caches: None,
            photos: None,
            trees: None,
        }
    }

    /// Answers the tree service's commands (`trees.sources`,
    /// `trees.get`) with `trees`, the node's.
    #[must_use]
    pub fn with_trees(mut self, trees: Arc<crate::trees::Trees>) -> Self {
        self.trees = Some(trees);
        self
    }

    /// Answers the photo-access layer's commands (`photo.get`,
    /// `photo.stream.read`, `photo.cancel`) with `photos`, the node's.
    #[must_use]
    pub fn with_photos(mut self, photos: Arc<crate::photo_access::Service>) -> Self {
        self.photos = Some(photos);
        self
    }

    /// Keeps the originals and thumbnails fetched from other nodes in the
    /// library's caches, `caches` (`library.thumbs.fetch`).
    #[must_use]
    pub fn with_caches(mut self, caches: Arc<crate::photo_access::cache::Caches>) -> Self {
        self.caches = Some(caches);
        self
    }

    /// Answers the promise commands with `promises`, the node's (with the
    /// kinds it runs), rather than one of its own (which runs imports
    /// only). An import by rule starts on them.
    #[must_use]
    pub fn with_promises(mut self, promises: Arc<promises::Promises<S>>) -> Self {
        self.promises = promises;
        self
    }

    /// Serves a desktop's windows' commands too.
    #[must_use]
    pub fn with_windows(mut self, windows: Arc<dyn WindowCommands>) -> Self {
        self.windows = Some(windows);
        self
    }

    /// The cursors its clients hold open.
    pub fn cursors(&self) -> &cursor::Cursors {
        &self.cursors
    }
}

impl<S: Store + Send + 'static> VaultService<S> {
    /// `commands.list`: the node's commands, then window `window`'s
    /// (`main` when not given), each with its scope; `filter` keeps those
    /// whose id, label or category holds its every word, `enabled_only`
    /// those that can run. A window that cannot answer leaves its
    /// commands out and says why (`window_error`).
    fn list(&self, params: &Value) -> Value {
        let filter = params["filter"].as_str().unwrap_or("");
        let enabled_only = params["enabled_only"].as_bool().unwrap_or(false);
        let window = params["window"].as_str().unwrap_or(MAIN_WINDOW);
        let mut commands: Vec<Value> = specs()
            .iter()
            .filter(|s| s.matches(filter))
            .map(|s| {
                let mut c = serde_json::to_value(s).expect("specs serialize");
                c["enabled"] = json!(true);
                c["scope"] = json!("node");
                c
            })
            .collect();
        let mut answer = json!({});
        if let Some(windows) = &self.windows {
            match windows.list(window) {
                Ok(listed) => commands.extend(
                    listed
                        .iter()
                        .filter(|c| c.matches(filter) && (c.enabled || !enabled_only))
                        .map(|c| {
                            let mut v = serde_json::to_value(c).expect("commands serialize");
                            v["scope"] = json!("window");
                            v["window"] = json!(window);
                            v
                        }),
                ),
                Err(e) => answer["window_error"] = json!(e),
            }
        }
        answer["commands"] = json!(commands);
        answer
    }

    /// `command.run`: command `id` with its `params`, as `origin` (or the
    /// call's `_meta.origin`). A node command runs as its method would; a
    /// window's (`scope: "window"`, or an id only a window knows) runs in
    /// window `window` (`main` when not given), refused with the reason
    /// it is greyed there.
    fn run_command(&self, params: &Value, call: &Call) -> Result<Value, Error> {
        let id = params["id"]
            .as_str()
            .ok_or_else(|| Error::invalid_params("`command.run` takes an `id`"))?;
        let origin = params["origin"]
            .as_str()
            .unwrap_or_else(|| origin_of(params))
            .to_string();
        admitted(&origin, call)?;
        let mut args = match &params["params"] {
            Value::Null => json!({}),
            v => v.clone(),
        };
        let scope = params["scope"].as_str();
        let node = specs().iter().any(|s| s.id == id);
        if scope != Some("window") && node {
            if let Some(fields) = args.as_object_mut() {
                fields.insert("_meta".into(), json!({ "origin": origin }));
            }
            return self.call(id, args, call);
        }
        let Some(windows) = self.windows.as_ref().filter(|_| scope != Some("node")) else {
            return Err(Error::method_not_found(id));
        };
        let window = params["window"].as_str().unwrap_or(MAIN_WINDOW);
        // Journaled once its outcome is known: run, or refused and why.
        let mut answer = match windows.run(id, args, &origin, window) {
            Ok(answer) => {
                self.bus.publish(
                    SOURCE,
                    None,
                    &CommandRan {
                        id,
                        origin: &origin,
                    },
                );
                answer
            }
            Err(reason) => {
                self.bus.publish(
                    SOURCE,
                    None,
                    &CommandRefused {
                        id,
                        origin: &origin,
                        reason: &reason,
                    },
                );
                return Err(Error::new(rpc::code::REFUSED, reason));
            }
        };
        if !answer.is_object() {
            answer = json!({ "result": answer });
        }
        answer["command"] = json!(id);
        answer["origin"] = json!(origin);
        answer["window"] = json!(window);
        Ok(answer)
    }

    fn run(&self, id: &str, params: &Value, call: &Call) -> Result<Value, String> {
        let origin = origin_of(params).to_string();
        // Thumbnails of other nodes' photos brought here now.
        if id == crate::shared::THUMBS_FETCH {
            return crate::shared::fetch_thumbnails(&self.vault, self.caches.as_deref(), params);
        }
        // An export names each image's copy as the node's layer would
        // serve it.
        if id == reads::EXPORT_PLAN
            && let Some(photos) = &self.photos
        {
            return reads::export_plan(&self.vault, photos, params);
        }
        // Every read of a photo's bytes asks the node's layer.
        if crate::photo_access::command::handles(id) {
            let photos = self
                .photos
                .as_ref()
                .ok_or("this node runs no photo access layer")?;
            return crate::photo_access::command::run(photos, id, params, &origin);
        }
        // An import of the history run again is that import, as asked now.
        let (again, expanded);
        let params = if id == library::AGAIN {
            again = library::again_params(&self.vault, params)?;
            &again
        } else if id == calibrate::LOOK_FIT {
            // A fit stops before its next photo once the call is
            // cancelled.
            let step = |_: usize, _: usize| !call.is_cancelled();
            let originals = crate::photo_access::Layer::new(self.photos.as_deref(), &origin);
            let done = calibrate::look::fit_with_progress(
                &self.vault,
                &originals,
                params,
                &origin,
                now(),
                &calibrate::look::shot,
                &step,
            )
            .map_err(|m| m.english)?;
            return Ok(with_changes(done.answer, &done.changes));
        } else if id != library::IMPORT {
            let (answer, changes) = run_on(
                &self.vault,
                &self.bus,
                self.photos.as_deref(),
                id,
                params,
                origin_of(params),
            )?;
            // A calibration write answers what it changed, for a client's
            // history to undo (a library write says it in its own answer).
            return Ok(if calibrate::handles(id) {
                with_changes(answer, &changes)
            } else {
                answer
            });
        } else if crate::import_promise::by_rule(params) {
            // An import by rule answers at once with its promise.
            let promise = crate::import_promise::start(&self.promises, params, &origin)?;
            return Ok(json!({ "promise": promise }));
        } else {
            // A profile named: its choices under the options given.
            expanded = crate::import_profiles::expand(&self.vault, params)?;
            &expanded
        };
        let paths: Vec<PathBuf> = params["paths"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(PathBuf::from)
            .collect();
        if paths.is_empty() {
            return Err("`library.import` needs `paths`, or a `source` and a `rule`".into());
        }
        let mut options = library::import_options(params, Some(call.cancel_flag()))?;
        options.origin = Some(origin);
        let mut files = Vec::new();
        let mut report = helios_library::import::import(
            &self.vault,
            &self.jobs,
            &paths,
            &options,
            now(),
            &mut |line| files.push(line.clone()),
        )?;
        // The cameras' default looks on the raws brought in, as the
        // desktop's import puts them.
        let looks = if params["camera_look"] == false {
            0
        } else {
            let photos = self.photos.as_deref();
            crate::calibrate::look::default_on_import(
                &self.vault,
                &mut report.changes,
                now(),
                &|id: &helios_vault::ImageId| {
                    crate::photo_access::background_original_on(photos, id)
                },
                &crate::calibrate::look::raw_camera,
            )
            .map_err(|m| m.english)?
        };
        self.bus
            .publish(SOURCE, None, &Imported { report: &report });
        Ok(json!({ "report": report, "files": files, "camera_looks": looks }))
    }
}

/// The origin a call's params carry (`_meta.origin`), else [`CONTROL`].
fn origin_of(params: &Value) -> &str {
    params["_meta"]["origin"].as_str().unwrap_or(CONTROL)
}

impl<S: Store + Send + 'static> Service for VaultService<S> {
    fn call(&self, method: &str, params: Value, call: &Call) -> Result<Value, Error> {
        match method {
            "node.hello" => return Ok(rpc::hello(&self.instance, "batch", &["batch"])),
            "commands.list" => return Ok(self.list(&params)),
            "command.run" => return self.run_command(&params, call),
            _ => {}
        }
        let Some(spec) = specs().into_iter().find(|s| s.id == method) else {
            return Err(Error::method_not_found(method));
        };
        let origin = origin_of(&params).to_string();
        admitted(&origin, call)?;
        let mut checked = params.clone();
        if let Some(fields) = checked.as_object_mut() {
            fields.remove("_meta");
        }
        validate(&spec.params, &checked)
            .map_err(|e| Error::invalid_params(format!("`{method}` refused its params: {e}")))?;
        if crate::trees::handles(method) {
            // Reads from memory, announced on no bus.
            let trees = self
                .trees
                .as_ref()
                .ok_or_else(|| Error::new(rpc::code::REFUSED, "this node runs no tree service"))?;
            let mut answer = trees
                .run(method, &checked)
                .map_err(|e| Error::new(rpc::code::REFUSED, e))?;
            answer["command"] = json!(method);
            answer["seq"] = json!(self.bus.last_seq());
            return Ok(answer);
        }
        if cursor::handles(method) {
            // Reads, announced on no bus: a page turned is not a change.
            let mut answer = self.cursors.run(
                &self.vault,
                method,
                &checked,
                call,
                std::time::Instant::now(),
            )?;
            answer["command"] = json!(method);
            answer["seq"] = json!(self.bus.last_seq());
            return Ok(answer);
        }
        if promises::handles(method) {
            if spec.read_only {
                let mut answer = self.promises.run(method, &checked, call)?;
                answer["command"] = json!(method);
                answer["seq"] = json!(self.bus.last_seq());
                return Ok(answer);
            }
            self.bus.publish(
                SOURCE,
                None,
                &CommandRan {
                    id: method,
                    origin: &origin,
                },
            );
            let mut answer = self.promises.run(method, &checked, call)?;
            answer["command"] = json!(method);
            answer["origin"] = json!(origin);
            answer["seq"] = json!(self.bus.last_seq());
            return Ok(answer);
        }
        self.bus.publish(
            SOURCE,
            None,
            &CommandRan {
                id: method,
                origin: &origin,
            },
        );
        match self.run(method, &params, call) {
            Ok(mut answer) => {
                answer["command"] = json!(method);
                answer["origin"] = json!(origin);
                // The bus's sequence once it ran: every event of a write
                // is at or below it, so a client whose cache has seen it
                // shows the write (docs/protocol.md, "A client cache").
                answer["seq"] = json!(self.bus.last_seq());
                Ok(answer)
            }
            Err(e) if call.is_cancelled() => {
                Err(Error::cancelled().with_data(json!({ "error": e })))
            }
            Err(e) => Err(Error::new(rpc::code::REFUSED, e)),
        }
    }

    /// An import stops before its next file, a camera look's fit before
    /// its next photo, a cursor window between chunks of rows, a
    /// promise's wait at once.
    fn cancellable(&self, method: &str) -> bool {
        method == library::IMPORT
            || method == library::AGAIN
            || method == calibrate::LOOK_FIT
            || method == "cursor.window"
            || method == "promises.wait"
    }

    /// A batch's steps run in the windows' group, by the batch's origin.
    fn group(&self, params: &Value) -> Option<rpc::Group> {
        let origin = params["origin"]
            .as_str()
            .unwrap_or_else(|| origin_of(params));
        self.windows.as_ref()?.group(origin)
    }
}

/// A node advertised to the clients of its vault: its command endpoint
/// served, its rendezvous file written, the vault's lock held. Dropped,
/// the rendezvous file goes first, then the endpoint's socket and the
/// lock.
#[derive(Debug)]
pub struct Advertised {
    rendezvous: PathBuf,
    dir: PathBuf,
    address: String,
    _lock: Lock,
}

impl Advertised {
    /// The command endpoint's address.
    pub fn address(&self) -> &str {
        &self.address
    }

    /// The rendezvous file.
    pub fn rendezvous(&self) -> &Path {
        &self.rendezvous
    }
}

impl Drop for Advertised {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.rendezvous);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A private folder for the endpoint's socket and token: Unix socket
/// paths are short, and a vault's folder may be deep.
fn runtime_dir() -> Result<PathBuf, String> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let dir = std::env::temp_dir().join(format!("helios-node-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    Ok(dir)
}

/// Serves `service` on an endpoint of its own and writes the rendezvous
/// file of the vault at `vault`, under the vault's lock. `None` when
/// another node holds the vault: this one is not advertised.
pub fn advertise(
    vault: &Path,
    service: Arc<dyn Service>,
    instance: &str,
) -> Result<Option<Advertised>, String> {
    let files = discovery::files(vault);
    let lock = match Lock::try_take(&files.lock) {
        Ok(Some(lock)) => lock,
        Ok(None) => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", files.lock.display())),
    };
    let dir = runtime_dir()?;
    let served = (|| {
        let (listen, token) = if cfg!(unix) {
            (Listen::Unix(dir.join("commands.sock")), None)
        } else {
            let token = helios_inspect::new_token();
            let file = dir.join("token");
            helios_inspect::transport::write_token(&file, &token)
                .map_err(|e| format!("{}: {e}", file.display()))?;
            (Listen::Tcp(([127, 0, 0, 1], 0).into()), Some((token, file)))
        };
        // Lines that are not JSON-RPC are refused.
        let older = |_: Value, _: &mut Connection<'_>| {
            Some(json!({ "ok": false, "error": "this endpoint speaks JSON-RPC 2.0 only" }))
        };
        let bound = helios_inspect::transport::serve_rpc_at(
            &listen,
            token.as_ref().map(|(t, _)| t.as_str()),
            older,
            service,
        )
        .map_err(|e| format!("cannot serve the node's commands: {e}"))?;
        let rendezvous = Rendezvous {
            address: bound.address.clone(),
            // The commands' endpoint answers `node.hello` too.
            inspect: bound.address.clone(),
            token_file: token.map(|(_, file)| file),
            instance: instance.into(),
            protocol: rpc::PROTOCOL.into(),
            pid: std::process::id(),
            vault: std::path::absolute(vault).unwrap_or_else(|_| vault.to_path_buf()),
        };
        rendezvous
            .write(&files.rendezvous)
            .map_err(|e| format!("{}: {e}", files.rendezvous.display()))?;
        Ok::<_, String>(bound.address)
    })();
    match served {
        Ok(address) => Ok(Some(Advertised {
            rendezvous: files.rendezvous,
            dir,
            address,
            _lock: lock,
        })),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use helios_inspect::client::Client;

    use super::*;

    #[test]
    fn an_aggregate_is_asked_as_a_read_only_request() {
        let bus = Arc::new(Bus::new());
        let vault = Arc::new(Vault::new(helios_vault::MemoryStore::default()));
        let dir = std::env::temp_dir().join(format!("helios-aggregate-ask-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut ids = Vec::new();
        for (n, focus) in [(1, Some(2.0)), (2, Some(6.0)), (3, None)] {
            let file = dir.join(format!("{n}.raw"));
            std::fs::write(&file, format!("frame {n}")).unwrap();
            let id = vault.import_file(&file, 1).unwrap();
            let signals = match focus {
                Some(f) => json!({ "taken": f64::from(n), "focus": f }),
                None => json!({ "taken": f64::from(n) }),
            };
            vault.set_signals(&id, Some(&signals)).unwrap();
            ids.push(id.hex());
        }
        std::fs::remove_dir_all(&dir).unwrap();
        let service = VaultService::new(vault, bus.clone(), Jobs::new(bus.clone()), "test");
        let client = Client::in_process(Arc::new(service)).with_origin("cli");
        let answer = client
            .request(
                "library.aggregate",
                json!({ "query": "", "measure": "focus", "op": "max" }),
            )
            .unwrap();
        assert_eq!(answer["images"], 3, "{answer}");
        let group = &answer["groups"][0];
        assert_eq!(group["value"], 6.0);
        assert_eq!(group["holders"], json!([ids[1]]));
        assert_eq!(group["missing"], json!([ids[2]]));
        let spec = crate::library::specs()
            .into_iter()
            .find(|s| s.id == "library.aggregate")
            .unwrap();
        assert!(spec.read_only);
        assert!(
            client
                .request("library.aggregate", json!({ "query": "", "op": "sum" }))
                .is_err()
        );
        let median = client
            .request(
                "library.aggregate",
                json!({ "query": "", "measure": "focus", "op": "median" }),
            )
            .unwrap();
        assert_eq!(median["groups"][0]["value"], 4.0, "{median}");
        let p = client
            .request(
                "library.aggregate",
                json!({ "query": "", "measure": "focus", "op": "percentile", "p": 100 }),
            )
            .unwrap();
        assert_eq!(p["groups"][0]["value"], 6.0, "{p}");
        assert!(
            client
                .request(
                    "library.aggregate",
                    json!({ "query": "", "measure": "focus", "op": "percentile" }),
                )
                .is_err()
        );
    }

    #[test]
    fn the_service_runs_the_library_commands_and_announces_them() {
        let bus = Arc::new(Bus::new());
        let heard = bus.subscribe();
        let service = VaultService::new(
            Arc::new(Vault::new(helios_vault::MemoryStore::default())),
            bus.clone(),
            Jobs::new(bus.clone()),
            "test",
        );
        let client = Client::in_process(Arc::new(service)).with_origin("cli");
        assert_eq!(client.hello().unwrap()["endpoint"], "batch");
        let listed = client.request("library.stacks.list", json!({})).unwrap();
        assert_eq!(listed["stacks"], json!([]));
        assert_eq!(listed["origin"], "cli");
        let ran = heard.try_recv().unwrap();
        assert_eq!(ran.kind, "helios.control.command");
        assert_eq!(ran.payload["origin"], "cli");
        // An import profile round-trips through the node's commands.
        let profile = json!({ "id": "", "name": "Monthly",
                              "choices": { "copy_folders": true, "layout": "month" } });
        let set = client
            .request("import.profiles.set", json!({ "profile": profile }))
            .unwrap();
        assert_eq!(set["id"], "monthly");
        let got = client
            .request("import.profiles.get", json!({ "id": "monthly" }))
            .unwrap();
        assert_eq!(got["profile"]["choices"]["layout"], "month");
        let listed = client.request("import.profiles.list", json!({})).unwrap();
        assert_eq!(listed["profiles"][0]["id"], "everyday");
        assert_eq!(listed["profiles"][1]["name"], "Monthly");
        let removed = client
            .request("import.profiles.remove", json!({ "id": "monthly" }))
            .unwrap();
        assert_eq!(removed["removed"], true);
        let refused = client
            .request("library.edit.head", json!({ "image": 3 }))
            .unwrap_err();
        assert!(
            refused.message.contains("refused its params"),
            "{refused:?}"
        );
        let unknown = client.request("export", json!({})).unwrap_err();
        assert_eq!(unknown.code, rpc::code::METHOD_NOT_FOUND);
        // The list is the registry the service runs, whole and in order:
        // derived from `specs`, so a module adding commands keeps it true.
        let commands = client.request("commands.list", json!({})).unwrap();
        let listed: Vec<&str> = commands["commands"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["id"].as_str().unwrap())
            .collect();
        let registry = specs();
        let expected: Vec<&str> = registry.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(listed, expected);
        let unique: std::collections::HashSet<&str> = listed.iter().copied().collect();
        assert_eq!(unique.len(), listed.len(), "a command id is listed twice");
    }

    /// A window with one command that applies and one that does not.
    struct Windows;

    impl WindowCommands for Windows {
        fn list(&self, window: &str) -> Result<Vec<WindowCommand>, String> {
            let command = |id: &str, reason: Option<&str>| WindowCommand {
                id: id.into(),
                label: id.into(),
                category: "View".into(),
                description: String::new(),
                params: json!({ "type": "object" }),
                keys: Vec::new(),
                icon: None,
                read_only: false,
                enabled: reason.is_none(),
                disabled_reason: reason.map(Into::into),
            };
            let export = (window != "main").then_some("Only in the Helios window");
            Ok(vec![command("view.zoom", None), command("export", export)])
        }

        fn run(&self, id: &str, _: Value, origin: &str, window: &str) -> Result<Value, String> {
            let listed = self.list(window)?;
            let c = listed.iter().find(|c| c.id == id).ok_or("no command")?;
            match &c.disabled_reason {
                Some(reason) => Err(reason.clone()),
                None => Ok(json!({ "ran": id, "as": origin })),
            }
        }
    }

    #[test]
    fn node_and_window_commands_are_one_list_and_run_by_id() {
        let bus = Arc::new(Bus::new());
        let heard = bus.subscribe();
        let service = VaultService::new(
            Arc::new(Vault::new(helios_vault::MemoryStore::default())),
            bus.clone(),
            Jobs::new(bus.clone()),
            "test",
        )
        .with_windows(Arc::new(Windows));
        let client = Client::in_process(Arc::new(service)).with_origin("agent:test");
        let listed = client.request("commands.list", json!({})).unwrap();
        let commands = listed["commands"].as_array().unwrap();
        let scoped = |id: &str| commands.iter().find(|c| c["id"] == id).unwrap().clone();
        assert_eq!(scoped("library.stacks.list")["scope"], "node");
        assert_eq!(scoped("view.zoom")["scope"], "window");
        assert_eq!(scoped("export")["enabled"], true);
        let import = client
            .request(
                "commands.list",
                json!({ "window": "import", "filter": "export" }),
            )
            .unwrap();
        let window: Vec<&Value> = import["commands"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["scope"] == "window")
            .collect();
        assert_eq!(window.len(), 1, "{import}");
        assert_eq!(window[0]["window"], "import");
        assert_eq!(window[0]["disabledReason"], "Only in the Helios window");
        let enabled = client
            .request(
                "commands.list",
                json!({ "window": "import", "enabled_only": true }),
            )
            .unwrap();
        assert!(
            !enabled["commands"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["id"] == "export")
        );
        let refused = client
            .request(
                "command.run",
                json!({ "id": "export", "window": "import", "origin": "agent:test" }),
            )
            .unwrap_err();
        assert_eq!(refused.code, rpc::code::REFUSED);
        assert_eq!(refused.message, "Only in the Helios window");
        let ran = client
            .request(
                "command.run",
                json!({ "id": "view.zoom", "origin": "agent:test" }),
            )
            .unwrap();
        assert_eq!(ran["as"], "agent:test");
        assert_eq!(ran["window"], "main");
        let events: Vec<_> = std::iter::from_fn(|| heard.try_recv().ok()).collect();
        assert!(
            events.iter().any(|e| e.kind == "helios.control.command"
                && e.payload["id"] == "view.zoom"
                && e.payload["origin"] == "agent:test"),
            "{events:?}"
        );
        // A node command runs through `command.run` as its method would.
        let stacks = client
            .request("command.run", json!({ "id": "library.stacks.list" }))
            .unwrap();
        assert_eq!(stacks["stacks"], json!([]));
        assert_eq!(stacks["origin"], "agent:test");
        let bad = client
            .request(
                "command.run",
                json!({ "id": "view.zoom", "origin": "robot" }),
            )
            .unwrap_err();
        assert_eq!(bad.code, rpc::code::ORIGIN_REFUSED);
    }

    /// A service with [`Windows`], and its bus.
    fn service_with_windows() -> (Arc<dyn Service>, Arc<Bus>) {
        let bus = Arc::new(Bus::new());
        let service = VaultService::new(
            Arc::new(Vault::new(helios_vault::MemoryStore::default())),
            bus.clone(),
            Jobs::new(bus.clone()),
            "test",
        )
        .with_windows(Arc::new(Windows));
        (Arc::new(service), bus)
    }

    /// A connection to the endpoint (another process: the CLI, an agent's
    /// shell, a script) cannot name itself the person at the desktop: the
    /// `user` origin is the desktop's own, in-process calls alone.
    #[cfg(unix)]
    #[test]
    fn a_connection_cannot_claim_the_user_origin() {
        use helios_inspect::transport::{Address, Listen};
        let (service, _bus) = service_with_windows();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let dir =
            std::env::temp_dir().join(format!("helios-origin-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("commands.sock");
        let older = |_: Value, _: &mut Connection<'_>| None;
        let _bound = helios_inspect::transport::serve_rpc_at(
            &Listen::Unix(socket.clone()),
            None,
            older,
            service.clone(),
        )
        .unwrap();
        let connect = |origin: &str| {
            Client::connect(&Address::Unix(socket.clone()))
                .unwrap()
                .with_origin(origin)
        };
        let agent = connect("agent:test");
        // A window command asked as the user: refused, never run as one.
        let claimed = agent
            .request(
                "command.run",
                json!({ "id": "view.zoom", "origin": "user" }),
            )
            .map(|answer| answer["as"].clone());
        let refused = claimed.expect_err("a connection ran a command as the user");
        assert_eq!(refused.code, rpc::code::ORIGIN_REFUSED, "{refused:?}");
        // A node command whose call names the user: refused too.
        let refused = connect("user")
            .request("library.stacks.list", json!({}))
            .map(|answer| answer["origin"].clone())
            .expect_err("a connection ran a node command as the user");
        assert_eq!(refused.code, rpc::code::ORIGIN_REFUSED, "{refused:?}");
        // As the agent it names, it runs.
        let ran = agent
            .request("command.run", json!({ "id": "view.zoom" }))
            .unwrap();
        assert_eq!(ran["as"], "agent:test");
        // The desktop's own calls, in process, are the user's.
        let desktop = Client::in_process(service).with_origin("user");
        let ran = desktop
            .request("command.run", json!({ "id": "view.zoom" }))
            .unwrap();
        assert_eq!(ran["as"], "user");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// One table of origins: the node's commands and the windows' accept
    /// the same names.
    #[test]
    fn the_node_and_the_windows_accept_the_same_origins() {
        let (service, _bus) = service_with_windows();
        let client = Client::in_process(service);
        for origin in [
            "user",
            "cli",
            "control",
            "midi",
            "agent:mcp",
            "script:x",
            "remote:phone",
            "",
            "agent:",
            "remote:",
            "robot",
            "agent:two words",
        ] {
            let node = crate::commands::check_origin(origin).is_ok();
            let window = client
                .request(
                    "command.run",
                    json!({ "id": "view.zoom", "origin": origin }),
                )
                .is_ok();
            assert_eq!(node, window, "`{origin}`: node {node}, window {window}");
        }
    }

    /// A window run refused is journaled as refused, with its reason,
    /// never as run.
    #[test]
    fn a_refused_window_run_is_journaled_as_refused() {
        let (service, bus) = service_with_windows();
        let heard = bus.subscribe();
        let client = Client::in_process(service).with_origin("agent:test");
        client
            .request("command.run", json!({ "id": "export", "window": "import" }))
            .unwrap_err();
        client
            .request("command.run", json!({ "id": "view.zoom" }))
            .unwrap();
        let events: Vec<_> = std::iter::from_fn(|| heard.try_recv().ok()).collect();
        let of = |id: &str| -> Vec<(String, Value)> {
            events
                .iter()
                .filter(|e| e.payload["id"] == id)
                .map(|e| (e.kind.to_string(), e.payload.clone()))
                .collect()
        };
        let export = of("export");
        assert_eq!(export.len(), 1, "{export:?}");
        assert_eq!(export[0].0, "helios.control.command.refused", "{export:?}");
        assert_eq!(export[0].1["reason"], "Only in the Helios window");
        assert_eq!(export[0].1["origin"], "agent:test");
        let zoom = of("view.zoom");
        assert_eq!(zoom.len(), 1, "{zoom:?}");
        assert_eq!(zoom[0].0, "helios.control.command", "{zoom:?}");
    }
}
