//! Helios behind egui-pop's host contract (`egui_pop::api::host`).
//!
//! egui-pop owns what is UI: command declarations, menus, the palette,
//! keys, focus, overlays. Running commands, keeping the journal and waking
//! the window belong to Helios, and [`HeliosHost`] plugs them in:
//!
//! - **commands** egui-pop hands over run on Helios's control surface,
//!   the command [`Registry`] that agents, scripts and the node reach as
//!   well; egui-pop's own commands (the palette, undo, the settings
//!   window) keep their in-process handlers. A handler that only queues
//!   work for the next frame takes a [`Resolver`] from [`Later`]: egui-pop
//!   then shows the command as running until the work is done, and never
//!   waits for it;
//! - **the journal** is Helios's [`Bus`]: egui-pop's events (a command
//!   dispatched, done or failed, a dialog answered, a toast shown) go on
//!   the bus beside the engine's, under `helios.gui.*` kinds, with their sequence
//!   number, source and cause, and egui-pop reads the bus back (`since`,
//!   `last_seq`): the host keeps no journal of egui-pop's own. A private
//!   command's arguments are left out of it ([`crate::privacy`]);
//! - **the store** holds the interface's own settings (focus mode, window
//!   place, the user's keys); Helios's values (node parameters, the
//!   viewport) stay in `helios_values`;
//! - **undo and redo**: the host owns the history egui-pop routes
//!   Ctrl+Z to and labels the Edit menu from ([`HeliosHistory`], over
//!   Helios's value store given by [`HeliosHost::with_values`]): its
//!   steps, their labels ("Undo drag exposure"), and an undo or redo as a
//!   step of its own, which the vault saves as a version (`persist`). The history groups egui-pop
//!   opens around a paste or a cut are groups of that store too, so a
//!   paste is one of its steps, and so are the groups a command opens
//!   (`Call::group`, through `Host::groups`). The interface settings keep their own
//!   undo, in the settings window;
//! - **the waker**: a thread follows the bus and asks for a frame when an
//!   event comes from elsewhere (a render done, a node's status);
//! - **the layout's document**: each workspace keeps its own
//!   (`workspaces/<workspace>/layout`, beside the interface's settings),
//!   named by the [`Workspace`] the shell switches; egui-pop loads and
//!   saves it.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use egui_pop::api::bus::{JobEventKind, JobPublisher};
use egui_pop::api::history::History;
use egui_pop::api::host::{self, Dispatch, Event, Groups as _, Host, Reply, Resolver, Seq, Waker};
use egui_pop::core::binding::SharedStore;
use egui_pop::model::commands::Origin as PopOrigin;
use egui_pop::model::values::GestureId as PopGestureId;
use egui_pop::model::when::WhenContext;
use helios_core::Bus;
use helios_shell::commands::{Origin, Registry};
use helios_shell::when::Context;
use serde_json::{Value as Json, json};

use crate::history::HeliosHistory;

/// Where a handler that finishes on a later frame takes its resolver: set
/// while the host runs a command, empty otherwise.
#[derive(Clone, Default)]
pub struct Later(Arc<Mutex<Option<Resolver>>>);

impl Later {
    /// The resolver of the command being run, if it has not been taken:
    /// whoever takes it gives the result later (the host replies
    /// `Reply::Later`).
    pub fn take(&self) -> Option<Resolver> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

    fn set(&self, r: Option<Resolver>) -> Option<Resolver> {
        std::mem::replace(
            &mut *self.0.lock().unwrap_or_else(PoisonError::into_inner),
            r,
        )
    }
}

/// The workspace whose layout egui-pop loads and saves: its key (see
/// [`workspace_key`]), none for the interface's one layout.
#[derive(Clone, Debug, Default)]
pub struct Workspace(Arc<Mutex<Option<String>>>);

impl Workspace {
    /// The workspace's key, if one is open.
    pub fn get(&self) -> Option<String> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Opens a workspace (its key), or none.
    pub fn set(&self, key: Option<String>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = key;
    }

    /// The document the layout is kept in.
    pub fn layout_document(&self) -> String {
        match self.get() {
            Some(key) => format!("workspaces/{key}/layout"),
            None => host::LAYOUT_DOCUMENT.into(),
        }
    }
}

/// A workspace directory's key: its path, every character but letters,
/// digits, `.` and `-` turned to `_`, so it names one folder.
pub fn workspace_key(path: &std::path::Path) -> String {
    helios_template::workspace::key(path)
}

/// The bus kinds egui-pop's events go under, by egui-pop's name.
const KINDS: &[(&str, &str)] = &[
    ("command.dispatched", "helios.gui.command.dispatched"),
    ("command.done", "helios.gui.command.done"),
    ("command.failed", "helios.gui.command.failed"),
    ("dialog.answered", "helios.gui.dialog.answered"),
    ("toast.shown", "helios.gui.toast.shown"),
    ("edit.undone", "helios.gui.edit.undone"),
    ("edit.redone", "helios.gui.edit.redone"),
    ("edit.undo_failed", "helios.gui.edit.undo_failed"),
    ("edit.redo_failed", "helios.gui.edit.redo_failed"),
    ("history.changed", "helios.gui.history.changed"),
    ("history.refused", "helios.gui.history.refused"),
];

/// What the kinds egui-pop's events go under start with.
const GUI: &str = "helios.gui.";

/// What a Helios job's facts start with (`helios.job.started`).
const JOB: &str = "helios.job.";

/// The name egui-pop's journal gives the fact kind `kind`: egui-pop's
/// own events (`helios.gui.*`) without their prefix, any other kind as
/// it is (a job's `helios.job.started` included: egui-pop's jobs centre
/// follows the typed events Helios publishes on `pop.job.event`, see
/// [`job_event_kind`], never journal names).
pub fn journal_name(kind: &str) -> &str {
    kind.strip_prefix(GUI).unwrap_or(kind)
}

/// The egui-pop job event a Helios job fact is (`helios.job.started` is
/// [`JobEventKind::Started`]); `None` for any other kind.
pub fn job_event_kind(kind: &str) -> Option<JobEventKind> {
    let moment = kind.strip_prefix(JOB)?;
    JobEventKind::ALL
        .into_iter()
        .find(|k| k.name().strip_prefix("job.") == Some(moment))
}

/// The names of the nodes the desktop's node knows, by vault id: a
/// linked node's job names it ([`on_node`]). Filled as the known nodes are
/// read (`nodes.list`).
static NODE_NAMES: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

/// Says the node of vault `vault_id` is called `name`.
pub fn name_node(vault_id: &str, name: &str) {
    NODE_NAMES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(vault_id.to_string(), name.to_string());
}

/// The name of the node of vault `vault_id`: its known name, else the
/// start of its vault id.
pub fn node_name(vault_id: &str) -> String {
    NODE_NAMES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(vault_id)
        .cloned()
        .unwrap_or_else(|| vault_id.chars().take(8).collect())
}

/// The registry icon a linked node's job carries before its title.
pub const NODE_JOB_ICON: &str = "phosphor:hard-drives";

/// A job fact as the jobs centre shows it: a linked node's job (its
/// `origin` `node:<vault id>`, set by the relay) starts with a badge, the
/// node's symbol muted before its title, whose tip names the node
/// (`On NAS`) for tooltips and screen readers. The title stays the job's.
///
/// The tip is in English, like the job titles a node sends: this thread
/// has no window to take a language from.
pub fn on_node(mut data: Json) -> Json {
    let Some(vault_id) = data["origin"]
        .as_str()
        .and_then(|o| o.strip_prefix(crate::relay::PREFIX))
        .map(str::to_string)
    else {
        return data;
    };
    if data.get("title").is_some() {
        let tip = helios_core::Message::new("gui-job-on-node", "On { $node }")
            .with("node", node_name(&vault_id))
            .english;
        data["badge"] = json!({ "icon": NODE_JOB_ICON, "tone": "muted", "tip": tip });
    }
    data
}

/// Where the job facts the bus carries go: egui-pop's publisher once the
/// application hands it over, the facts seen before kept until then.
#[derive(Default)]
struct JobRoute {
    publisher: Option<JobPublisher>,
    waiting: Vec<(String, JobEventKind, Json)>,
}

impl JobRoute {
    fn say(&mut self, source: &str, kind: JobEventKind, data: Json) {
        match &self.publisher {
            Some(p) => p.publish(source, kind, data),
            None => self.waiting.push((source.to_string(), kind, data)),
        }
    }

    fn set(&mut self, publisher: JobPublisher) {
        for (source, kind, data) in self.waiting.drain(..) {
            publisher.publish(&source, kind, data);
        }
        self.publisher = Some(publisher);
    }
}

/// The kind of an egui-pop event whose name is not in [`KINDS`]; its
/// name goes in the payload.
const OTHER: &str = "helios.gui.event";

/// The fact kinds egui-pop's events go under, each with egui-pop's data.
pub const FACTS: &[helios_core::FactDecl] = {
    use helios_core::FactDecl;
    const DATA: &str = "egui-pop's event data";
    &[
        FactDecl::json(
            "helios.gui.command.dispatched",
            DATA,
            "A command was dispatched",
        ),
        FactDecl::json("helios.gui.command.done", DATA, "A command ran"),
        FactDecl::json("helios.gui.command.failed", DATA, "A command failed"),
        FactDecl::json("helios.gui.dialog.answered", DATA, "A dialog was answered"),
        FactDecl::json("helios.gui.toast.shown", DATA, "A toast was shown"),
        FactDecl::json("helios.gui.edit.undone", DATA, "An edit was undone"),
        FactDecl::json("helios.gui.edit.redone", DATA, "An edit was redone"),
        FactDecl::json("helios.gui.edit.undo_failed", DATA, "An undo failed"),
        FactDecl::json("helios.gui.edit.redo_failed", DATA, "A redo failed"),
        FactDecl::json(
            "helios.gui.history.changed",
            DATA,
            "The edit history changed",
        ),
        FactDecl::json(
            "helios.gui.history.refused",
            DATA,
            "The edit history refused a step",
        ),
        FactDecl::json(
            OTHER,
            "{ name, data }",
            "Any other egui-pop event, by its name",
        ),
    ]
};

/// Helios as egui-pop's host.
pub struct HeliosHost {
    registry: Arc<Mutex<Registry>>,
    bus: Arc<Bus>,
    later: Later,
    store: SharedStore,
    waker: Arc<Mutex<Waker>>,
    /// Where the bus's job facts go, for egui-pop's jobs centre.
    jobs: Arc<Mutex<JobRoute>>,
    /// Helios's values, whose steps undo and redo walk.
    values: Option<Arc<Mutex<helios_values::Store>>>,
    /// The history egui-pop reaches: the steps of `values`.
    history: Option<HeliosHistory>,
    workspace: Workspace,
}

impl HeliosHost {
    /// A host running commands on `registry` and journaling on `bus`;
    /// starts the thread that wakes the window on the bus's events.
    pub fn new(registry: Arc<Mutex<Registry>>, bus: Arc<Bus>, store: SharedStore) -> Self {
        let waker: Arc<Mutex<Waker>> = Arc::default();
        let jobs: Arc<Mutex<JobRoute>> = Arc::default();
        let events = bus.subscribe();
        let wake = waker.clone();
        let route = jobs.clone();
        std::thread::Builder::new()
            .name("helios-gui-waker".into())
            .spawn(move || {
                // Ends when the bus is gone. The GUI's own events are
                // published on its thread, which is awake already. A burst
                // (a node's progress, relayed) asks for one frame. A job's
                // fact (this process's or a node's, relayed) is also said
                // to egui-pop's jobs centre, typed, in bus order.
                while let Ok(first) = events.recv() {
                    let mut from_elsewhere = false;
                    for e in std::iter::once(first).chain(events.try_iter()) {
                        from_elsewhere |= !e.kind.starts_with(GUI);
                        // A followed node's job facts taken in by the
                        // facts link (`relayed:<name>`) come by its job
                        // relay already, named as the node's.
                        if let Some(kind) = job_event_kind(e.kind)
                            && !e.source.starts_with(crate::relay::RELAYED)
                        {
                            route.lock().unwrap_or_else(PoisonError::into_inner).say(
                                &e.source,
                                kind,
                                on_node(e.payload),
                            );
                        }
                    }
                    if from_elsewhere {
                        let w = wake.lock().unwrap_or_else(PoisonError::into_inner).clone();
                        w.wake();
                    }
                }
            })
            .expect("a thread for the GUI's waker");
        Self {
            registry,
            bus,
            later: Later::default(),
            store,
            waker,
            jobs,
            values: None,
            history: None,
            workspace: Workspace::default(),
        }
    }

    /// Undo and redo walk the steps of these values; the history's
    /// snapshots are kept in `snapshots`.
    pub fn with_values(
        mut self,
        values: Arc<Mutex<helios_values::Store>>,
        snapshots: crate::edit_snapshots::Shared,
    ) -> Self {
        self.history = Some(
            HeliosHistory::new(values.clone())
                .with_snapshots(snapshots)
                .with_waker(self.waker.clone()),
        );
        self.values = Some(values);
        self
    }

    /// The library's steps (imports) are kept in `library`.
    pub fn with_library(mut self, library: crate::library_history::LibraryHistory) -> Self {
        self.history = self.history.map(|h| h.with_library(library));
        self
    }

    /// The history's hover preview lists what differs through `i18n`.
    pub fn with_i18n(mut self, i18n: egui_pop::i18n::I18n) -> Self {
        self.history = self.history.map(|h| h.with_i18n(i18n));
        self
    }

    /// The workspace whose layout egui-pop keeps (shared: the shell
    /// switches it).
    pub fn workspace(&self) -> Workspace {
        self.workspace.clone()
    }

    /// Where queuing handlers take their resolver.
    pub fn later(&self) -> Later {
        self.later.clone()
    }
}

/// egui-pop's origin as Helios's.
pub fn to_helios(origin: &PopOrigin) -> Origin {
    match origin {
        PopOrigin::User => Origin::User,
        PopOrigin::Agent(n) => Origin::Agent(n.clone()),
        PopOrigin::Script(n) => Origin::Script(n.clone()),
        PopOrigin::Device(_) => Origin::Midi,
        PopOrigin::Remote(n) => Origin::Remote(n.clone()),
    }
}

/// Helios's origin as egui-pop's.
pub fn to_pop(origin: &Origin) -> PopOrigin {
    match origin {
        Origin::User => PopOrigin::User,
        Origin::Agent(n) => PopOrigin::Agent(n.clone()),
        Origin::Script(n) => PopOrigin::Script(n.clone()),
        Origin::Midi => PopOrigin::Device("midi".into()),
        Origin::Remote(n) => PopOrigin::Remote(n.clone()),
    }
}

/// egui-pop's context as Helios's `when` context (depths dropped: Helios
/// clauses test values only).
pub fn context_of(cx: &WhenContext) -> Context {
    let mut out = Context::new();
    for (k, v, _) in cx.iter() {
        out.set(k, v);
    }
    out
}

impl Host for HeliosHost {
    fn dispatch(&mut self, d: &Dispatch<'_>) -> Reply {
        if d.has_local() {
            return Reply::Done(d.run_local().unwrap_or_else(|| Err("no handler".into())));
        }
        let (pending, resolver) = host::pending();
        self.later.set(Some(resolver));
        let result = self
            .registry
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .run(
                d.command.as_str(),
                d.args.clone(),
                to_helios(d.origin),
                &context_of(d.context),
            );
        let taken = self.later.set(None).is_none();
        match result {
            Ok(_) if taken => Reply::Later(pending),
            r => Reply::Done(r),
        }
    }

    fn publish(&mut self, source: &str, cause: Option<Seq>, name: &str, data: Json) -> Option<Seq> {
        // A private command's arguments stay out of the journal, which
        // agents, the log's trace and bug reports read.
        let data = crate::privacy::redact(name, data);
        // The desktop's own facts said through egui-pop's handle (the
        // studio topologies, the contracts) go under their declared kind.
        let own = crate::studio_topologies::FACTS
            .iter()
            .chain(crate::panel_contracts::FACTS)
            .find(|f| f.kind == name)
            .map(|f| f.kind);
        Some(
            match KINDS
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, k)| *k)
                .or(own)
            {
                Some(kind) => self.bus.publish_value(source, cause, kind, data),
                None => self.bus.publish_value(
                    source,
                    cause,
                    OTHER,
                    json!({ "name": name, "data": data }),
                ),
            },
        )
    }

    fn last_seq(&self) -> Option<Seq> {
        Some(self.bus.last_seq())
    }

    fn since(&self, seq: Seq) -> Option<Vec<Event>> {
        let missed = self.bus.missed(seq);
        if missed > 0 {
            log::warn!(
                target: "helios",
                "bus: a reader at seq {seq} fell behind the journal, {missed} events lost to it"
            );
        }
        let events = self
            .bus
            .since(seq)
            .into_iter()
            .map(|e| {
                let (name, data) = if e.kind == OTHER {
                    (
                        e.payload["name"].as_str().unwrap_or(OTHER).to_string(),
                        e.payload["data"].clone(),
                    )
                } else {
                    (journal_name(e.kind).to_string(), e.payload)
                };
                Event {
                    seq: e.seq,
                    source: e.source,
                    cause: e.cause,
                    name,
                    data,
                }
            })
            .collect();
        Some(events)
    }

    fn store(&self) -> SharedStore {
        self.store.clone()
    }

    fn set_waker(&mut self, waker: Waker) {
        *self.waker.lock().unwrap_or_else(PoisonError::into_inner) = waker;
    }

    fn set_job_publisher(&mut self, publisher: JobPublisher) {
        self.jobs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .set(publisher);
    }

    fn layout_document(&self) -> Option<String> {
        Some(self.workspace.layout_document())
    }

    fn history(&mut self) -> Option<&mut dyn History> {
        self.history.as_mut().map(|h| h as &mut dyn History)
    }

    // A paste or a cut is one step of Helios's values, the steps undo
    // walks: egui-pop's group is a group of that store, and a target's
    // writes carry it (`helios_values::GestureId` of the same number).
    // Without values, nothing is grouped.
    fn begin_group(&mut self, origin: &PopOrigin, label: &str) -> Option<PopGestureId> {
        ValueGroups(self.values.clone()?).begin(origin, label)
    }

    fn end_group(&mut self, group: PopGestureId, keep: bool) {
        if let Some(values) = self.values.clone() {
            ValueGroups(values).end(group, keep);
        }
    }

    // The same groups for a command's `Call::group`, opened while the
    // host dispatches it (and is out of reach): one step of Helios's
    // values as well, so it reaches the history undo walks.
    fn groups(&self) -> Option<Rc<dyn host::Groups>> {
        let values = self.values.clone()?;
        Some(Rc::new(ValueGroups(values)))
    }
}

/// History groups of Helios's values: what is written in one is one step
/// of the history undo walks.
struct ValueGroups(Arc<Mutex<helios_values::Store>>);

impl host::Groups for ValueGroups {
    fn begin(&self, origin: &PopOrigin, label: &str) -> Option<PopGestureId> {
        let g = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .begin_group(to_helios(origin), label);
        Some(PopGestureId(g.0))
    }

    fn end(&self, group: PopGestureId, keep: bool) {
        let mut v = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let g = helios_values::GestureId(group.0);
        if keep {
            v.end(g);
        } else {
            v.cancel(g);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use egui_pop::api::{App, Ctx, Plugin, PluginError};
    use egui_pop::model::commands::CommandSpec;
    use egui_pop::model::ids::{CommandId, PluginId};
    use helios_shell::commands::CommandSpec as HeliosSpec;

    use super::*;

    struct Declares;

    impl Plugin for Declares {
        fn id(&self) -> PluginId {
            PluginId::from_static("test.declares")
        }

        fn connect(&mut self, ctx: &mut Ctx<'_>) -> Result<(), PluginError> {
            for id in ["test.now", "test.later"] {
                ctx.declare(CommandSpec::new(CommandId::new(id).unwrap(), id, "Test"))?;
            }
            Ok(())
        }
    }

    fn app() -> (App, Arc<Bus>, mpsc::Receiver<Resolver>) {
        let registry = Arc::new(Mutex::new(Registry::new()));
        let bus = Arc::new(Bus::new());
        let host = HeliosHost::new(registry.clone(), bus.clone(), Arc::default());
        let later = host.later();
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        {
            let mut r = registry.lock().unwrap();
            r.register(
                HeliosSpec::new("test.now", "now", "Test"),
                |args, origin| Ok(json!({ "args": args, "origin": origin })),
            )
            .unwrap();
            r.register(
                HeliosSpec::new("test.later", "later", "Test"),
                move |_, _| {
                    let resolver = later.take().ok_or("no resolver")?;
                    tx.lock().unwrap().send(resolver).unwrap();
                    Ok(json!({ "queued": true }))
                },
            )
            .unwrap();
        }
        let app = App::builder()
            .host(host)
            .plugin(Declares)
            .build(&egui::Context::default())
            .unwrap();
        (app, bus, rx)
    }

    #[test]
    fn every_kind_the_host_publishes_and_the_desktop_holds_is_declared_once() {
        let declared: Vec<_> = FACTS.iter().map(|d| d.kind).collect();
        for (_, kind) in KINDS {
            assert!(declared.contains(kind), "{kind} is in no table");
        }
        assert!(declared.contains(&OTHER));
        let mut all: Vec<_> = crate::FACTS
            .iter()
            .flat_map(|t| t.iter().map(|d| d.kind))
            .collect();
        let n = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), n, "a kind declared twice");
        assert!(crate::bus().declared("helios.node.link").is_some());
    }

    #[test]
    fn commands_run_on_helios_s_registry_with_their_origin() {
        let (mut app, bus, _) = app();
        let reply = app.run(
            &CommandId::from_static("test.now"),
            json!(3),
            PopOrigin::Agent("a1".into()),
        );
        assert_eq!(
            reply.now(),
            Some(Ok(
                json!({ "args": 3, "origin": { "kind": "agent", "id": "a1" } })
            ))
        );
        // On the bus: dispatched, then done caused by it.
        let events = bus.since(0);
        let kinds: Vec<_> = events.iter().map(|e| e.kind).collect();
        assert_eq!(
            kinds,
            ["helios.gui.command.dispatched", "helios.gui.command.done"]
        );
        assert_eq!(events[1].cause, Some(events[0].seq));
        assert_eq!(events[0].source, "agent:a1");
        // egui-pop reads them back under its names.
        let back = app.handle().events_since(0);
        assert_eq!(back[1].name, "command.done");
        assert_eq!(back[1].data["result"]["args"], json!(3));
        // The last event is the bus's, read through the host.
        assert_eq!(app.handle().last_event(), bus.last_seq());
        assert_eq!(app.handle().last_event(), events[1].seq);
    }

    #[test]
    fn a_queued_command_runs_until_its_result_arrives_without_holding_a_frame() {
        let (mut app, bus, resolvers) = app();
        let id = CommandId::from_static("test.later");
        assert!(matches!(
            app.run(&id, json!(null), PopOrigin::User),
            Reply::Later(_)
        ));
        assert!(app.handle().running(&id));
        let resolver = resolvers.try_recv().unwrap();
        std::thread::spawn(move || resolver.resolve(Err("the vault is read-only".into())))
            .join()
            .unwrap();
        assert_eq!(app.settle(), 1);
        assert!(!app.handle().running(&id));
        let last = app.handle().history().last().unwrap().clone();
        assert_eq!(last.result, Err("the vault is read-only".into()));
        assert_eq!(
            bus.since(0).last().unwrap().kind,
            "helios.gui.command.failed"
        );
    }

    #[test]
    fn a_job_s_facts_are_typed_job_events_for_egui_pop_s_jobs_centre() {
        let (app, bus, _) = app();
        bus.publish_value(
            "jobs",
            None,
            helios_core::jobs::STARTED,
            json!({ "id": "export-1" }),
        );
        // The bus fact keeps its name in the journal egui-pop reads.
        let e = app.handle().events_since(0);
        assert_eq!(e[0].name, helios_core::jobs::STARTED);
        assert_eq!(
            job_event_kind(helios_core::jobs::STARTED),
            Some(JobEventKind::Started)
        );
        assert_eq!(
            job_event_kind(helios_core::jobs::ITEM_FAILED),
            Some(JobEventKind::ItemFailed)
        );
        assert_eq!(job_event_kind("helios.node.link"), None);
        assert_eq!(job_event_kind("job.started"), None);
        assert_eq!(journal_name("helios.node.link"), "helios.node.link");
        assert_eq!(journal_name("helios.gui.command.done"), "command.done");
    }

    #[test]
    fn job_facts_seen_before_the_publisher_wait_for_it_in_order() {
        let mut route = JobRoute::default();
        route.say("jobs", JobEventKind::Started, json!({ "id": "a" }));
        route.say("jobs", JobEventKind::Finished, json!({ "id": "a" }));
        assert_eq!(route.waiting.len(), 2);
        route.set(JobPublisher::default());
        assert!(route.waiting.is_empty());
        assert!(route.publisher.is_some());
    }

    #[test]
    fn other_events_keep_their_name_and_events_from_elsewhere_wake_the_window() {
        let (app, bus, _) = app();
        app.handle()
            .publish("app", None, "plugin.thing", json!({ "n": 1 }));
        let e = app.handle().events_since(0);
        assert_eq!(e[0].name, "plugin.thing");
        assert_eq!(e[0].data, json!({ "n": 1 }));
        assert_eq!(bus.since(0)[0].kind, OTHER);

        let bus = Arc::new(Bus::new());
        let mut host = HeliosHost::new(Arc::default(), bus.clone(), Arc::default());
        let (tx, woken) = mpsc::channel();
        let tx = Mutex::new(tx);
        host.set_waker(Waker::new(move || {
            let _ = tx.lock().unwrap().send(());
        }));
        // The GUI's own events do not wake it; an engine's does.
        host.publish("user", None, "command.dispatched", json!(null));
        bus.publish_value("engine", None, "engine.render", json!(null));
        woken
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("woken by the engine's event");
        assert!(woken.try_recv().is_err(), "woken once");
    }

    /// Declares Helios's commands as the shell does
    /// (`plugins::declared`): `library.folder` private, `vault.rate` not.
    struct DeclaresHelios(Vec<HeliosSpec>);

    impl Plugin for DeclaresHelios {
        fn id(&self) -> PluginId {
            PluginId::from_static("test.helios")
        }

        fn connect(&mut self, ctx: &mut Ctx<'_>) -> Result<(), PluginError> {
            let d = crate::plugins::Declarations::default();
            for spec in &self.0 {
                ctx.declare(crate::plugins::declared(spec, &d)?)?;
            }
            Ok(())
        }
    }

    #[test]
    fn a_private_command_s_arguments_stay_out_of_the_journal_and_the_agents_view() {
        let registry = Arc::new(Mutex::new(Registry::new()));
        let bus = Arc::new(Bus::new());
        let specs = [
            HeliosSpec::new("library.folder", "Folder", "Library"),
            HeliosSpec::new("vault.rate", "Rate", "Library"),
        ];
        for spec in &specs {
            registry
                .lock()
                .unwrap()
                .register(spec.clone(), |_, _| Ok(json!({ "ok": true })))
                .unwrap();
        }
        let mut app = App::builder()
            .host(HeliosHost::new(registry, bus.clone(), Arc::default()))
            .debug_bridge(egui_pop::core::debug::BridgeMode::ReadOnly)
            .plugin(DeclaresHelios(specs.to_vec()))
            .build(&egui::Context::default())
            .unwrap();
        let folder = CommandId::from_static("library.folder");
        let rate = CommandId::from_static("vault.rate");
        assert!(app.handle().command(&folder).unwrap().private);
        assert!(!app.handle().command(&rate).unwrap().private);

        let secret = "/home/someone/Pictures/Family";
        let agent = PopOrigin::Agent("a1".into());
        let reply = app.run(&folder, json!({ "path": secret }), agent.clone());
        assert_eq!(
            reply.now(),
            Some(Ok(json!({ "ok": true }))),
            "it still runs"
        );
        app.run(&rate, json!({ "stars": 3 }), agent);

        // The bus's journal: the private dispatch without its arguments,
        // the other one as it was.
        let dispatched: Vec<_> = bus
            .since(0)
            .into_iter()
            .filter(|e| e.kind == "helios.gui.command.dispatched")
            .collect();
        assert_eq!(dispatched.len(), 2);
        assert_eq!(
            dispatched[0].payload,
            json!({ "command": "library.folder", "args": crate::privacy::REDACTED, "private": true })
        );
        assert_eq!(
            dispatched[1].payload,
            json!({ "command": "vault.rate", "args": { "stars": 3 } })
        );
        // What an agent reads of the journal (the bridge's `journal`).
        let seen = app
            .handle()
            .debug_call("journal", "since", &json!({ "seq": 0 }));
        assert!(seen.ok, "{}", seen.message);
        let seen = seen.data.to_string();
        assert!(!seen.contains(secret), "the path reached the agent: {seen}");
        assert!(seen.contains("\"stars\":3"), "{seen}");
    }

    #[test]
    fn a_command_s_groups_are_steps_of_helios_s_values() {
        let host = HeliosHost::new(Arc::default(), Arc::new(Bus::new()), Arc::default());
        assert!(host.groups().is_none(), "no values, nothing grouped");

        let values = Arc::new(Mutex::new(helios_values::Store::new()));
        values.lock().unwrap().declare(
            "exposure.ev",
            helios_values::Descriptor::float("Exposure", -3.0, 3.0, 0.0),
        );
        let host = host.with_values(values.clone(), Arc::default());
        let groups = host.groups().expect("groups of Helios's values");
        let g = groups.begin(&PopOrigin::User, "Two steps").unwrap();
        for _ in 0..2 {
            values
                .lock()
                .unwrap()
                .set(
                    helios_values::Set::new(
                        "exposure.ev",
                        helios_values::Change::Step(1),
                        Origin::User,
                    )
                    .gesture(helios_values::GestureId(g.0)),
                )
                .unwrap();
        }
        assert_eq!(values.lock().unwrap().open_gesture(), Some("Two steps"));
        groups.end(g, true);
        let v = values.lock().unwrap();
        assert_eq!(v.open_gesture(), None);
        assert_eq!(v.undo_steps().len(), 1, "one undo step");
        assert_eq!(v.undo_steps()[0].label, "Two steps");
    }
}
