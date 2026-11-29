//! The workspace open on the desktop, kept live with its files (see
//! `docs/templates.md`, "Editing a workspace"):
//!
//! - **Agents go through the desktop.** While a desktop holds a workspace
//!   open, it serves the workspace's requests on an endpoint of its own
//!   (JSON lines, as a node's inspect endpoint: a Unix socket in the
//!   user's runtime directory, loopback TCP with a session token where
//!   there are none) and says where in the workspace's files
//!   (`workspace::HOLDER`). The node's MCP tools (`helios_workspace_*`)
//!   find it there and send their request rather than writing the files
//!   under the desktop: an edit, a reset or an import is one step of the
//!   desktop's Edit > Undo, a dry run answers from what the desktop
//!   shows. The requests are answered on the UI thread, at the next
//!   frame; one the desktop has not answered in [`ANSWER_DEADLINE`] is
//!   dropped and the agent told.
//! - **Files changed outside it are reloaded.** A thread watches the
//!   workspace's files and asks for a frame when they change; the desktop
//!   then compares them, part by part (the network and the rest, the
//!   copy of the layout), with what it last wrote or read there: a part
//!   whose files hold what it wrote (the same content, touched or not)
//!   is no change, and a part left alone keeps what the desktop shows.
//!   A change is taken in as one undo step, part by part
//!   (`workspace::merge`): a part only the files changed is taken, a part
//!   only the desktop changed is kept, and a part both changed is taken
//!   from the files, the desktop's own version one Edit > Undo back, and
//!   a warning says which. The same check runs before each of the
//!   desktop's own writes, so a save never writes over a change it has
//!   not seen.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

use helios_core::Message;
use helios_shell::commands::Origin;
use helios_template::workspace::{self, Files, Hashes, Holder, State};
use serde_json::{Value, json};

use super::{Shell, lock};

/// How long an agent's request waits for the desktop to answer it.
pub const ANSWER_DEADLINE: Duration = Duration::from_secs(20);
/// How often the watcher looks at the workspace's files.
const WATCH_EVERY: Duration = Duration::from_millis(500);
/// Where a change found in the files comes from, on the undo step.
const FILES: &str = "workspace files";
/// Who an agent's request is run as.
const AGENT: &str = "mcp";

/// An agent's request waiting for the UI thread.
struct Pending {
    request: Value,
    reply: Sender<Value>,
    /// The agent stopped waiting: not run.
    dropped: Arc<AtomicBool>,
}

/// What the endpoint's and the watcher's threads share with the shell.
#[derive(Default)]
struct Shared {
    pending: Mutex<VecDeque<Pending>>,
    arrived: Condvar,
    /// The watcher saw the files change.
    changed: AtomicBool,
    /// The desktop is closing: requests are sent back to the files.
    closed: AtomicBool,
    /// What the files held, part by part, when the desktop last wrote or
    /// read them: the watcher says nothing of files that still hold it.
    known: Mutex<Option<Hashes>>,
    waker: Mutex<Option<egui::Context>>,
}

impl Shared {
    fn wake(&self) {
        if let Some(ctx) = lock(&self.waker).as_ref() {
            ctx.request_repaint();
        }
    }
}

/// The desktop's hold on its workspace: its endpoint and the watcher.
pub(super) struct Live {
    files: Files,
    holder: Option<Holder>,
    shared: Arc<Shared>,
}

/// Each endpoint of this process gets its own name (a Unix socket's).
#[cfg(unix)]
static ENDPOINTS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Where a Unix endpoint goes: the user's runtime directory, else the
/// temporary one.
#[cfg(unix)]
fn socket_path() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|d| d.is_dir())
        .unwrap_or_else(std::env::temp_dir);
    let n = ENDPOINTS.fetch_add(1, Ordering::Relaxed);
    dir.join(format!("helios-desktop-{}-{n}.sock", std::process::id()))
}

/// The files the watcher looks at, with when each last changed and its
/// size: the workspace's state (the copy of its layout included) and its
/// pointer; egui-pop's own layout document is its to save.
fn fingerprint(files: &Files) -> Vec<(PathBuf, Option<SystemTime>, u64)> {
    fn walk(dir: &std::path::Path, out: &mut Vec<(PathBuf, Option<SystemTime>, u64)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let path = e.path();
            match e.metadata() {
                Ok(m) if m.is_dir() => walk(&path, out),
                Ok(m) => out.push((path, m.modified().ok(), m.len())),
                Err(_) => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(&files.own.join(workspace::STATE_DIR), &mut out);
    if let Ok(m) = std::fs::metadata(files.own.join(workspace::POINTER)) {
        out.push((
            files.own.join(workspace::POINTER),
            m.modified().ok(),
            m.len(),
        ));
    }
    out.sort();
    out
}

impl Live {
    /// Starts serving the workspace's requests and watching its files.
    /// Without an endpoint (none could be opened) the files are still
    /// watched, and agents write them.
    pub(super) fn start(files: &Files) -> (Live, Option<String>) {
        let shared = Arc::new(Shared::default());
        let (holder, problem) = match serve(&shared) {
            Ok(holder) => match files.hold(&holder) {
                Ok(()) => (Some(holder), None),
                Err(e) => (None, Some(e)),
            },
            Err(e) => (None, Some(e)),
        };
        let watched = files.clone();
        let watcher = Arc::downgrade(&shared);
        std::thread::spawn(move || {
            // A change is said once the files stay as they are for one
            // look: a save under way is never read half written.
            let mut last = fingerprint(&watched);
            let mut seen = last.clone();
            loop {
                std::thread::sleep(WATCH_EVERY);
                let Some(shared) = watcher.upgrade() else {
                    return;
                };
                if shared.closed.load(Ordering::Relaxed) {
                    return;
                }
                let now = fingerprint(&watched);
                if now != seen {
                    seen = now;
                } else if now != last {
                    last = now;
                    // Files rewritten with what the desktop wrote (its
                    // own save, a touch) are no change.
                    let known = *lock(&shared.known);
                    if known == Some(watched.hashes()) {
                        continue;
                    }
                    {
                        let _pending = lock(&shared.pending);
                        shared.changed.store(true, Ordering::Relaxed);
                        shared.arrived.notify_all();
                    }
                    shared.wake();
                }
            }
        });
        (
            Live {
                files: files.clone(),
                holder,
                shared,
            },
            problem,
        )
    }

    /// Where agents reach the desktop for this workspace.
    pub(super) fn holder(&self) -> Option<&Holder> {
        self.holder.as_ref()
    }

    /// Tells the watcher what the files hold as the desktop knows them.
    pub(super) fn know(&self, hashes: Hashes) {
        *lock(&self.shared.known) = Some(hashes);
    }

    /// Stops serving: the requests waiting are sent back to the files,
    /// and the workspace is no longer said to be held.
    pub(super) fn close(&mut self) {
        if self.shared.closed.swap(true, Ordering::Relaxed) {
            return;
        }
        for p in lock(&self.shared.pending).drain(..) {
            let _ = p.reply.send(gone());
        }
        if let Some(h) = self.holder.take() {
            self.files.release(h.pid);
            #[cfg(unix)]
            if h.token.is_none() {
                let _ = std::fs::remove_file(&h.address);
            }
        }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.close();
    }
}

/// The answer that sends an agent back to the files: no desktop holds
/// the workspace (any more).
fn gone() -> Value {
    json!({ "ok": false, "gone": true, "error": "the desktop no longer holds this workspace" })
}

/// Opens the endpoint: each request is queued for the UI thread, which
/// is asked for a frame, and answered once it ran (or dropped at the
/// deadline).
fn serve(shared: &Arc<Shared>) -> Result<Holder, String> {
    let queue = Arc::downgrade(shared);
    let handler = move |request: Value| -> Value {
        let Some(shared) = queue.upgrade() else {
            return gone();
        };
        if shared.closed.load(Ordering::Relaxed) {
            return gone();
        }
        let (reply, answer) = channel();
        let dropped = Arc::new(AtomicBool::new(false));
        lock(&shared.pending).push_back(Pending {
            request,
            reply,
            dropped: dropped.clone(),
        });
        shared.arrived.notify_all();
        shared.wake();
        drop(shared);
        answer.recv_timeout(ANSWER_DEADLINE).unwrap_or_else(|_| {
            dropped.store(true, Ordering::Relaxed);
            json!({ "ok": false, "error": format!(
                "the desktop holding this workspace did not answer within {} s (a window that draws no frame, minimized, answers once it draws again): the request was dropped",
                ANSWER_DEADLINE.as_secs()
            ) })
        })
    };
    #[cfg(unix)]
    {
        let path = socket_path();
        let bound =
            helios_inspect::transport::serve_at(&helios_inspect::Listen::Unix(path), None, handler)
                .map_err(|e| format!("the workspace's endpoint: {e}"))?;
        Ok(Holder {
            pid: std::process::id(),
            address: bound.address,
            token: None,
        })
    }
    #[cfg(not(unix))]
    {
        let token = helios_inspect::new_token();
        let listen = helios_inspect::Listen::Tcp(([127, 0, 0, 1], 0).into());
        let bound = helios_inspect::transport::serve_at(&listen, Some(&token), handler)
            .map_err(|e| format!("the workspace's endpoint: {e}"))?;
        Ok(Holder {
            pid: std::process::id(),
            address: bound.address,
            token: Some(token),
        })
    }
}

impl Shell {
    /// Where agents reach this desktop for its workspace, while it holds
    /// one open.
    pub fn workspace_holder(&self) -> Option<Holder> {
        self.focus.edit.as_ref()?.live.as_ref()?.holder().cloned()
    }

    /// Waits until an agent's request waits for the next frame, at most
    /// `timeout`: what a headless desktop (a test, a survival scenario)
    /// runs its frames on.
    pub fn wait_workspace_request(&self, timeout: Duration) -> bool {
        self.wait_live(timeout, false)
    }

    /// Waits until the watcher saw the workspace's files change, at most
    /// `timeout`.
    pub fn wait_workspace_files(&self, timeout: Duration) -> bool {
        self.wait_live(timeout, true)
    }

    fn wait_live(&self, timeout: Duration, files: bool) -> bool {
        let Some(live) = self.focus.edit.as_ref().and_then(|e| e.live.as_ref()) else {
            return false;
        };
        let deadline = Instant::now() + timeout;
        let mut pending = lock(&live.shared.pending);
        let waiting = |pending: &VecDeque<Pending>| {
            if files {
                !live.shared.changed.load(Ordering::Relaxed)
            } else {
                pending.is_empty()
            }
        };
        while waiting(&pending) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            pending = live
                .shared
                .arrived
                .wait_timeout(pending, left)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
        true
    }

    /// Lets the workspace go: agents write its files again.
    pub(super) fn release_workspace(&mut self) {
        if let Some(live) = self.focus.edit.as_mut().and_then(|e| e.live.as_mut()) {
            live.close();
        }
    }

    /// Once per frame: the files looked at again when the watcher saw
    /// them change, then the agents' requests answered.
    pub(super) fn follow_workspace(&mut self, ctx: &egui::Context) {
        let Some(live) = self.focus.edit.as_ref().and_then(|e| e.live.as_ref()) else {
            return;
        };
        let shared = live.shared.clone();
        // A headless shell (a test's) is never woken by the watcher or
        // the endpoint: what they bring is taken at the next frame the
        // test draws, so the files settling after the window is set up
        // ask no frames of their own and a test's `run` ends.
        if !self.core.still {
            let mut waker = lock(&shared.waker);
            if waker.is_none() {
                *waker = Some(ctx.clone());
            }
        }
        if shared.changed.swap(false, Ordering::Relaxed) {
            self.check_workspace_files();
        }
        let pending: Vec<Pending> = lock(&shared.pending).drain(..).collect();
        for p in pending {
            if p.dropped.load(Ordering::Relaxed) {
                continue;
            }
            let answer = self.workspace_request(&p.request);
            let _ = p.reply.send(answer);
        }
    }

    /// What the workspace's files hold now, when it is not what the
    /// desktop last wrote or read there: a part whose files hold what it
    /// knows (the network and the rest, or the copy of the layout) comes
    /// as the desktop knows it, so only the part changed is compared and
    /// reloaded.
    pub(super) fn changed_outside(&self) -> Option<State> {
        let edit = self.focus.edit.as_ref()?;
        let now = edit.files.hashes();
        let (network, layout) = (
            now.network != edit.known.network,
            now.layout != edit.known.layout,
        );
        if !(network || layout) {
            return None;
        }
        let mut theirs = edit.files.load_on_disk().ok()?;
        let base = edit.disk_state().ok()?;
        if !network {
            theirs = State {
                bundle: helios_template::Bundle {
                    layout: theirs.bundle.layout,
                    ..base.bundle.clone()
                },
                ..base.clone()
            };
        }
        if !layout {
            theirs.bundle.layout = base.bundle.layout;
        }
        (theirs.to_json() != edit.disk).then_some(theirs)
    }

    /// Remembers what the workspace's files hold now as what the desktop
    /// wrote or read there: the parts named, the others as they were (a
    /// change made outside to them is still to be taken in).
    pub(super) fn know_workspace_files(&mut self, network: bool, layout: bool) {
        let Some(edit) = &mut self.focus.edit else {
            return;
        };
        let now = edit.files.hashes();
        if network {
            edit.known.network = now.network;
        }
        if layout {
            edit.known.layout = now.layout;
        }
        if let Some(live) = &edit.live {
            live.know(edit.known);
        }
    }

    /// The listener of egui-pop's `layout.changed` keeping the copy of the
    /// layout with the workspace's state ([`LAYOUT_COPY`]), after
    /// egui-pop saved its own document (`layout.save`, the one owner of
    /// that save): said once per change, once its gesture ended, so
    /// nothing here compares the layout each pass. The copy needs the
    /// shell, so it is taken at the shell's next turn of the pass.
    ///
    /// [`LAYOUT_COPY`]: crate::workspace_applied::LAYOUT_COPY
    pub(super) fn listen_layout_changed(&mut self) {
        let due = self.focus.layout_copy_due.clone();
        let bus = self.core.app.handle().bus();
        if let Err(e) = crate::workspace_applied::listen_layout_copy(&*bus, move || due.set(true)) {
            self.notes.push(format!("pop.layout.changed: {e}"));
        }
    }

    /// Writes the copy of the layout kept with the workspace's state as
    /// the layout shown (egui-pop just saved its own document), so a
    /// reload never brings back an older one. Not while the files hold a
    /// layout changed outside and not taken in yet.
    pub(super) fn keep_layout_copy(&mut self) {
        let layout = self.own_layout();
        let Some(edit) = &mut self.focus.edit else {
            return;
        };
        if edit.files.hashes().layout != edit.known.layout {
            return;
        }
        match edit.files.save_layout_copy(&layout) {
            Ok(_) => {
                if let Ok(text) = serde_json::from_str::<Value>(&layout.to_json()) {
                    edit.disk["layout"] = text;
                }
                self.know_workspace_files(false, true);
            }
            Err(e) => self.warn(
                Message::new(
                    "gui-layout-not-saved",
                    "The layout was not saved: { $error }",
                )
                .with("error", e),
            ),
        }
    }

    /// Takes in a change made to the workspace's files outside the
    /// desktop, as one undo step (see the module's documentation).
    /// Returns the parts taken from the files, and those the desktop had
    /// changed too; `None` when the files hold what the desktop wrote.
    pub fn check_workspace_files(&mut self) -> Option<(Vec<String>, Vec<String>)> {
        let theirs = self.changed_outside()?;
        Some(self.reload_workspace(theirs))
    }

    /// Merges `theirs` (the files) into what the desktop shows.
    pub(super) fn reload_workspace(&mut self, theirs: State) -> (Vec<String>, Vec<String>) {
        let names = |v: &[&str]| v.iter().map(ToString::to_string).collect::<Vec<_>>();
        let Some(edit) = self.focus.edit.as_ref() else {
            return Default::default();
        };
        // The copy of the layout in the files is kept as the layout shown
        // ([`Shell::keep_layout_copy`]): the desktop changed it when it
        // differs from that copy.
        let base = edit.disk_state();
        let Some(ours) = self.workspace_state() else {
            return Default::default();
        };
        let base = base.map(|mut b| {
            b.bundle.layout = self.own_panels(b.bundle.layout);
            b
        });
        let mut compared = theirs.clone();
        compared.bundle.layout = self.own_panels(theirs.bundle.layout.clone());
        let merged = match base.and_then(|b| workspace::merge(&b, &ours, &compared)) {
            Ok(m) => m,
            Err(e) => {
                self.warn(
                    Message::new(
                        "gui-workspace-reload-failed",
                        "The workspace's files changed outside Helios and could not be read: { $error }",
                    )
                    .with("error", e),
                );
                return Default::default();
            }
        };
        if let Some(edit) = &mut self.focus.edit {
            // The files as they are now: what the step below writes over.
            edit.disk = theirs.to_json();
        }
        self.know_workspace_files(true, true);
        if merged.taken.is_empty() {
            // Nothing new in the files; what the desktop shows goes there.
            if ours.to_json() != theirs.to_json() {
                self.write_workspace(&ours);
            }
            return Default::default();
        }
        let origin = Origin::Remote(FILES.into());
        let next = merged.state.clone();
        if let Err(e) =
            self.workspace_step_as_is("reload the workspace's files", &origin, |_| Ok(next))
        {
            self.warn(e);
        }
        let parts = merged.taken.join(", ");
        if merged.both.is_empty() {
            self.note(
                Message::new(
                    "gui-workspace-reloaded",
                    "The workspace's files changed outside Helios: { $parts } reloaded",
                )
                .with("parts", parts),
            );
        } else {
            self.warn(
                Message::new(
                    "gui-workspace-reloaded-both",
                    "The workspace's files changed outside Helios while you changed it too: { $both } taken from the files (Edit > Undo gives yours back)",
                )
                .with("both", merged.both.join(", ")),
            );
        }
        (names(&merged.taken), names(&merged.both))
    }

    /// Answers an agent's workspace request (the node's MCP tools, the
    /// same `cmd` and arguments as on the files), as the wire carries it:
    /// `{ok, answer}` or `{ok: false, error}`; `gone` when this desktop
    /// does not hold the workspace named.
    pub fn workspace_request(&mut self, request: &Value) -> Value {
        let held = self.focus.edit.as_ref().map(|e| e.files.own.clone());
        let named = request["workspace"]
            .as_str()
            .map(|w| Files::new(&self.edit_config(), std::path::Path::new(w)).own);
        if held.is_none() || held != named {
            return gone();
        }
        // The request is one group of the desktop's undo: what the agent
        // changes through it is one step, the agent's, labelled with the
        // name it gave, if any.
        let name = request["group"].as_str().filter(|g| !g.trim().is_empty());
        lock(&self.core.values).begin_request(Origin::Agent(AGENT.into()), name);
        let answer = self.agent_workspace(request);
        let group = lock(&self.core.values).end_request();
        match answer {
            Ok(mut answer) => {
                if let Some(o) = answer.as_object_mut() {
                    o.insert("via".into(), json!("desktop"));
                    if let Some(g) = group {
                        o.insert("group".into(), json!(g));
                    }
                }
                json!({ "ok": true, "answer": answer })
            }
            Err(error) => json!({ "ok": false, "error": error }),
        }
    }

    fn edit_config(&self) -> PathBuf {
        self.focus
            .edit
            .as_ref()
            .map(|e| e.config.clone())
            .unwrap_or_default()
    }

    fn agent_workspace(&mut self, request: &Value) -> Result<Value, String> {
        let origin = Origin::Agent(AGENT.into());
        let dry = request["dry_run"].as_bool().unwrap_or(false);
        match request["cmd"].as_str().unwrap_or_default() {
            "workspace.parts" => {
                self.workspace_parts(request["source"].as_str().filter(|s| !s.is_empty()))
            }
            "workspace.state" => Ok(self
                .workspace_state()
                .ok_or("no workspace is open")?
                .to_json()),
            "workspace.edit" => {
                let now = self.workspace_state().ok_or("no workspace is open")?;
                let next = now.edited(&request["changes"])?;
                let problems = next.problems(&self.workspace_catalogue());
                let answer = json!({ "problems": problems, "dry_run": dry });
                if dry {
                    return Ok(answer);
                }
                if !problems.is_empty() {
                    return Err(problems.join("; "));
                }
                self.edit_workspace(&request["changes"], &origin)?;
                Ok(answer)
            }
            "workspace.reset" => self.reset_workspace(dry, &origin),
            "workspace.import_parts" => {
                let mut answer = self.import_workspace_parts(request, &origin)?;
                if answer.get("problems").is_none() {
                    answer["problems"] = json!([]);
                }
                Ok(answer)
            }
            "workspace.save_as_template" => self.save_workspace_as_template(request),
            "network.delegate" => self.delegate_nodes(request, &origin),
            "subworkspace.delete" => self.delete_subworkspace(request, &origin),
            cmd if cmd.starts_with("macro.") => self.macro_command(cmd, request, &origin),
            cmd if cmd.starts_with("workshop.") => self.workshop_command(cmd, request, &origin),
            cmd if helios_template::network::is_command(cmd) => {
                self.network_command(cmd, request, &origin)
            }
            "workspace.undo" => self.agent_undo(&origin),
            cmd if cmd.starts_with("context.") => crate::contexts::agent_tool(
                self.core.app.handle(),
                &self.focus.subworkspaces,
                request,
                AGENT,
            ),
            cmd if cmd.starts_with("clipboard.") => self.agent_clipboard(cmd, request, &origin),
            cmd if cmd.starts_with("history.") => self.agent_history(cmd, request),
            other => Err(format!("no workspace tool `{other}`")),
        }
    }

    /// An agent's clipboard tool (`helios_clipboard`, `helios_copy`,
    /// `helios_paste`): egui-pop's `clipboard.*` commands run as the agent,
    /// in its own slot unless it names another the owner lets it use.
    fn agent_clipboard(
        &mut self,
        cmd: &str,
        request: &Value,
        origin: &Origin,
    ) -> Result<Value, String> {
        // The arguments given (a tool's left-out ones come as null).
        let pick = |keys: &[&str]| -> Value {
            keys.iter()
                .filter_map(|k| {
                    let v = &request[*k];
                    (!v.is_null()).then(|| ((*k).to_string(), v.clone()))
                })
                .collect::<serde_json::Map<_, _>>()
                .into()
        };
        match cmd {
            "clipboard.state" => {
                let mut answer = self.run(
                    "clipboard.offers",
                    pick(&["slot", "target"]),
                    origin.clone(),
                )?;
                if request["payload"] == true {
                    let read = self.run("clipboard.read", pick(&["slot"]), origin.clone())?;
                    answer["payload"] = read["item"]["payload"].clone();
                }
                Ok(answer)
            }
            "clipboard.copy" if !request["format"].is_null() => {
                if request["data"].is_null() {
                    return Err("an item given whole needs its `data`".into());
                }
                if request["dry_run"] == true {
                    return Ok(json!({
                        "dry_run": true,
                        "kind": request["format"],
                        "title": request["title"],
                    }));
                }
                self.run(
                    "clipboard.write",
                    pick(&["slot", "format", "data", "title"]),
                    origin.clone(),
                )
            }
            "clipboard.copy" => {
                if request["source"].is_null() {
                    return Err("a copy needs a `source`, or a `format` and its `data`".into());
                }
                self.run(
                    "clipboard.copy",
                    pick(&["source", "slot", "cut", "dry_run"]),
                    origin.clone(),
                )
            }
            "clipboard.paste" => self.run(
                "clipboard.paste",
                pick(&[
                    "target",
                    "slot",
                    "format",
                    "transform",
                    "parts",
                    "if_rev",
                    "dry_run",
                ]),
                origin.clone(),
            ),
            other => Err(format!("no clipboard tool `{other}`")),
        }
    }

    /// An agent's `history.*` tool (the node's MCP `helios_history_*`),
    /// answered by this desktop: egui-pop's command of that name, run in
    /// the interface as an agent, through the same steps as the keys and
    /// the History panel (a hook vetoing an undo vetoes it too).
    ///
    /// An agent walks only its own steps (`HeliosHistory`'s lane);
    /// `history.undo` with a `group` undoes that batch of the agent's
    /// alone, even under later steps that left its values alone.
    fn agent_history(&mut self, cmd: &str, request: &Value) -> Result<Value, String> {
        let origin = egui_pop::model::commands::Origin::Agent(AGENT.into());
        if cmd == "history.undo"
            && let Some(group) = request["group"].as_u64()
        {
            return self.agent_undo_group(request, group, &origin);
        }
        let id = egui_pop::model::ids::CommandId::new(cmd).map_err(|e| e.to_string())?;
        let mut args = request.clone();
        if let Some(o) = args.as_object_mut() {
            for k in ["cmd", "workspace", "config", "group"] {
                o.remove(k);
            }
            // An agent has no focused view: with no scope named, its undo
            // or redo goes to the history holding the newest step, so it
            // is refused when that step is the user's (egui-pop routes a
            // scope-less undo by the window's focus, which is the user's).
            if matches!(cmd, "history.undo" | "history.redo")
                && o.get("scope").is_none_or(Value::is_null)
                && let Some(scope) = self.newest_scope(cmd == "history.redo")
            {
                o.insert("scope".into(), json!(scope.as_str()));
            }
        }
        match self.core.app.run(&id, args, origin) {
            egui_pop::api::host::Reply::Done(r) => r,
            egui_pop::api::host::Reply::Later(_) => Ok(json!({ "queued": true })),
        }
    }

    /// The value store's history whose undo (or, with `redo`, redo) line
    /// ends on the newest step, if any line holds one.
    fn newest_scope(&self, redo: bool) -> Option<egui_pop::api::history::ScopeId> {
        use helios_values::HistoryScope;
        let store = lock(&self.core.values);
        HistoryScope::ALL
            .into_iter()
            .filter_map(|h| {
                let line = if redo {
                    store.redo_steps_of(h)
                } else {
                    store.undo_steps_of(h)
                };
                line.last().map(|s| (s.id, h))
            })
            .max_by_key(|(id, _)| *id)
            .map(|(_, h)| crate::history::scope_id(h))
    }

    /// `history.undo` with a `group`: that batch of the agent's undone
    /// alone, in the value store's history named by `scope` (`edit` or
    /// `workspace`; by default the one holding the batch).
    fn agent_undo_group(
        &mut self,
        request: &Value,
        group: u64,
        origin: &egui_pop::model::commands::Origin,
    ) -> Result<Value, String> {
        use egui_pop::api::history::Request;
        let scope = if let Some(s) = request["scope"].as_str() {
            egui_pop::api::history::ScopeId::new(s).map_err(|e| format!("`scope`: {e}"))?
        } else {
            // None named: the history holding the batch.
            let store = lock(&self.core.values);
            let workspace = store
                .undo_steps_of(helios_values::HistoryScope::Workspace)
                .iter()
                .any(|s| s.group == Some(group));
            if workspace {
                crate::history::WORKSPACE
            } else {
                crate::history::EDIT
            }
        };
        let mut ask = Request::new(scope);
        if let Some(rev) = request["if_rev"].as_u64() {
            ask = ask.if_rev(rev);
        }
        if request["dry_run"] == true {
            ask = ask.dry_run();
        }
        let walked = crate::history::HeliosHistory::new(self.core.values.clone())
            .undo_group(&ask, group, origin)
            .map_err(|r| r.reason)?;
        if !walked.dry_run {
            self.sync_workspace();
        }
        serde_json::to_value(&walked).map_err(|e| e.to_string())
    }

    /// An agent's undo on the desktop: the workspace history's last step,
    /// when an agent made it; never the user's.
    fn agent_undo(&mut self, origin: &Origin) -> Result<Value, String> {
        use helios_values::HistoryScope;
        let mut store = lock(&self.core.values);
        let last = store
            .undo_steps_of(HistoryScope::Workspace)
            .last()
            .ok_or("nothing to undo in this workspace")?;
        let agents = matches!(last.origin, Origin::Agent(_));
        let workspace = last
            .changes
            .iter()
            .all(|(p, _, _)| p == super::WORKSPACE_STATE);
        if !(agents && workspace) {
            return Err(format!(
                "the desktop's last step (`{}`) is not an agent's step on the workspace: undo it on the desktop",
                last.label
            ));
        }
        let label = store
            .in_history(HistoryScope::Workspace, |s| s.undo(origin))
            .map_err(|e| e.to_string())?
            .unwrap_or_default();
        drop(store);
        self.sync_workspace();
        Ok(json!({ "undone": label }))
    }
}
