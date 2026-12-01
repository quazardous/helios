//! The value store: every value a widget or an agent edits lives here, at a
//! stable path, never in a widget (see `docs/widgets.md`).
//!
//! - Paths: `node/<node>/<param>` for a module's parameters and
//!   `bypass/<node>` for its bypass (both mirrored onto the graph, which
//!   renders), `settings/<key>`, `view/<key>`.
//! - Each path has a [`Descriptor`]: type, hard and soft range, fine and
//!   coarse steps, unit, display scale and precision, default, label,
//!   choices. A module's come from its manifest and its parameter hints.
//!   A text may name a path on disk ([`PathHint`]): forms then offer to
//!   browse for it.
//! - Every write is a [`Set`]: an absolute value, a relative step, reset,
//!   top or bottom, with its origin. The answer says what was applied and
//!   whether it was clamped; a refusal says why and gives the current value.
//! - During a gesture (a drag), the paths it touched belong to it: a write
//!   from another origin is refused. Otherwise the last writer wins; a
//!   writer may ask to write only if nothing changed since it read
//!   (`if_seq`).
//! - Every change is announced on the bus (`helios.values.param_changed`: path, old, new,
//!   origin, sequence); a write equal to the value changes nothing and
//!   announces nothing, so a change never loops back.
//! - A change hook ([`Store::on_change`]): the host hears each change in
//!   one go ([`Changed`]: a write, an undo or a redo step, a gesture
//!   cancelled or ended, a preview shown or left, the history cleared or
//!   left), with the paths it changed, its sequence numbers, its origin
//!   and whether the history moved. It is called under the store's
//!   lock: it must not take the store again (a host queues a request).
//! - Undo: one step per gesture or group, else one per write; a cancelled
//!   gesture puts its values back and is no step. Each step keeps the
//!   place of the context stack it was made in ([`Store::set_place`]), so
//!   an undo made elsewhere can say where it went back to.
//! - Requests: while an origin's request is open ([`Store::begin_request`],
//!   an agent's tool call), every step that origin makes joins the
//!   request's group (under the name it gave, if any), and steps of one group
//!   that follow each other are one step. A group can be undone alone,
//!   out of order, when no later step touched its values
//!   ([`Store::undo_group`]); so can one step ([`Store::undo_step`]).
//! - History scopes ([`HistoryScope`]): a step is the workspace's when
//!   it changed a `workspace/…` path (a graph edit), the plugins' when it
//!   changed only `plugin/…` paths (a plugin's own values), else the open
//!   image's. Each scope has its own line, undone and redone apart
//!   ([`Store::in_history`]). Another image opening leaves the image's
//!   line ([`Store::leave_image`]); the workspace's and the plugins' stay
//!   undoable.
//! - Replaced steps: the redo list a new step drops is kept as a line
//!   leaving from the step it came after ([`Store::replaced_steps`]), and
//!   a jump reaches it ([`Store::jump_replaced`]).
//! - A preview ([`Store::set_preview`]): the values at a point of the
//!   history ([`Store::values_at`]) shown by the graph in place of the
//!   store's own, nothing written; ending it shows the live values again.
//! - A scope ([`Store::set_scope`]): while the user is inside a
//!   sub-workspace, a write to a node outside it (`node/…`, `bypass/…`)
//!   is refused, whoever writes; an undo or a redo still puts back what
//!   its step changed.

#[cfg(test)]
mod amend;
mod commands;
mod graph;
mod history_scope;
mod image_lines;
mod points;
mod preview;

pub use commands::{register, value_from_json, value_to_json};
pub use graph::{BYPASS, Keep, Rebound, bind_node, bypass_path, node_path, rebind, sync};
pub use history_scope::{HistoryScope, PLUGIN_PATHS, WORKSPACE_PATHS};
pub use image_lines::{PARKED_STEPS, step_bytes};

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use helios_core::{Bus, Event, ParamHint, ParamKind, ParamSpec, ParamWidget, Value};
use helios_shell::commands::Origin;
use serde::{Deserialize, Serialize};

/// The fact kinds this crate publishes.
pub const FACTS: &[helios_core::FactDecl] =
    &[helios_core::FactDecl::of::<ParamChanged>("A value changed")];

/// The type of a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Type {
    Float,
    Int,
    Bool,
    Choice,
    Floats,
    Ints,
    Text,
}

/// What a path names: a directory or a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PathKind {
    Dir,
    File,
}

/// A text that names a path on disk: what it names and, for a file, the
/// extensions accepted (none: any). A form shows it with a Browse button.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PathHint {
    pub kind: PathKind,
    /// Without the dot, lowercase (`jpg`, `xmp`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<String>,
    /// The chooser's title, a task ("Choose the export folder"); none: the
    /// field's label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The key the chooser's last folder is remembered under; none: the
    /// form's command and the field's key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
    /// What the chooser calls the extensions' filter ("Enrolment files");
    /// none: the extensions joined.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter_name: Option<String>,
}

impl PathHint {
    /// Whether a file's name has an accepted extension.
    pub fn accepts(&self, path: &std::path::Path) -> bool {
        self.extensions.is_empty()
            || path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| self.extensions.iter().any(|x| x.eq_ignore_ascii_case(e)))
    }
}

/// What a value is and how it is shown and moved.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Descriptor {
    #[serde(rename = "type")]
    pub ty: Type,
    pub label: String,
    pub description: String,
    pub default: Value,
    /// What the value can be, at most.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hard: Option<(f64, f64)>,
    /// What a slider spans; past it up to `hard` only when forced.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub soft: Option<(f64, f64)>,
    pub step: f64,
    pub coarse: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// Shown value = value × scale.
    pub display_scale: f64,
    /// Decimals shown.
    pub precision: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    /// How many values a list holds at most.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    /// How many bytes a text holds at most.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capacity: Option<u32>,
    /// A text that names a path on disk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<PathHint>,
    /// Kept out of the history (a view's zoom and position): a write is
    /// announced like any other but never makes an undo step, so it is
    /// never undone and never commits (nothing to save).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub transient: bool,
    /// A slider for it is logarithmic: equal ratios take equal lengths.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub logarithmic: bool,
    /// Its module offers a picker for it (a button at the slider's end).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub picker: bool,
    /// A list drawn by an image tool (a curve, a colour wheel).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub widget: Option<ParamWidget>,
    /// The module whose parameter this is (a node's value), so an
    /// interface finds its translations (`param-<module>-<name>`); `None`
    /// for every other value.
    #[serde(skip)]
    pub module: Option<String>,
    /// The section a panel shows it under, a heading of its own (a
    /// macro's exposed parameters, grouped by its author); `None`:
    /// ungrouped.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

/// Decimals enough to show one step.
fn precision_of(step: f64) -> u32 {
    if step >= 1.0 || step <= 0.0 {
        0
    } else {
        (-step.log10()).ceil() as u32
    }
}

impl Descriptor {
    fn base(ty: Type, label: &str, default: Value) -> Self {
        Self {
            ty,
            label: label.into(),
            description: String::new(),
            default,
            hard: None,
            soft: None,
            step: 1.0,
            coarse: 10.0,
            unit: None,
            display_scale: 1.0,
            precision: 0,
            choices: Vec::new(),
            count: None,
            capacity: None,
            path: None,
            transient: false,
            logarithmic: false,
            picker: false,
            widget: None,
            module: None,
            group: None,
        }
    }

    /// The same value kept out of the history (see
    /// [`Descriptor::transient`]).
    pub fn transient(mut self) -> Self {
        self.transient = true;
        self
    }

    /// A float in `[min, max]`, its fine step a hundredth of the range.
    pub fn float(label: &str, min: f64, max: f64, default: f64) -> Self {
        let step = if max > min { (max - min) / 100.0 } else { 0.01 };
        Self {
            hard: Some((min, max)),
            step,
            coarse: step * 10.0,
            precision: precision_of(step),
            ..Self::base(Type::Float, label, Value::Float(default))
        }
    }

    pub fn int(label: &str, min: i64, max: i64, default: i64) -> Self {
        Self {
            hard: Some((min as f64, max as f64)),
            ..Self::base(Type::Int, label, Value::Int(default))
        }
    }

    pub fn bool(label: &str, default: bool) -> Self {
        Self::base(Type::Bool, label, Value::Bool(default))
    }

    pub fn choice(label: &str, choices: &[&str], default: &str) -> Self {
        Self {
            choices: choices
                .iter()
                .map(std::string::ToString::to_string)
                .collect(),
            ..Self::base(Type::Choice, label, Value::Choice(default.into()))
        }
    }

    pub fn text(label: &str, default: &str) -> Self {
        Self::base(Type::Text, label, Value::Text(default.into()))
    }

    /// A text naming a directory or a file, empty by default; for a file,
    /// the extensions accepted (none: any).
    pub fn path(label: &str, kind: PathKind, extensions: &[&str]) -> Self {
        Self {
            path: Some(PathHint {
                kind,
                extensions: extensions.iter().map(|e| e.to_lowercase()).collect(),
                title: None,
                purpose: None,
                filter_name: None,
            }),
            ..Self::base(Type::Text, label, Value::Text(String::new()))
        }
    }

    /// A path's chooser title, a task ("Open a workspace") rather than the
    /// field's label; nothing for a value that names no path.
    pub fn dialog_title(mut self, title: &str) -> Self {
        if let Some(p) = &mut self.path {
            p.title = Some(title.into());
        }
        self
    }

    /// The key a path's chooser remembers its last folder under (default:
    /// the form's command and the field's key); nothing for a value that
    /// names no path.
    pub fn dialog_purpose(mut self, key: &str) -> Self {
        if let Some(p) = &mut self.path {
            p.purpose = Some(key.into());
        }
        self
    }

    /// What a path's chooser calls its extensions' filter ("Enrolment
    /// files"); nothing for a value that names no path.
    pub fn filter_name(mut self, name: &str) -> Self {
        if let Some(p) = &mut self.path {
            p.filter_name = Some(name.into());
        }
        self
    }

    /// From a module's parameter and its hint, if any.
    pub fn from_spec(spec: &ParamSpec, hint: Option<&ParamHint>) -> Self {
        let mut d = match &spec.kind {
            ParamKind::Float { min, max, default } => Self::float(&spec.name, *min, *max, *default),
            ParamKind::Int { min, max, default } => Self::int(&spec.name, *min, *max, *default),
            ParamKind::Bool { default } => Self::bool(&spec.name, *default),
            ParamKind::Choice { options, default } => {
                let options: Vec<&str> = options.iter().map(String::as_str).collect();
                Self::choice(&spec.name, &options, default)
            }
            ParamKind::Floats {
                count, min, max, ..
            } => {
                let step = if max > min { (max - min) / 100.0 } else { 0.01 };
                Self {
                    hard: Some((*min, *max)),
                    count: Some(*count),
                    step,
                    coarse: step * 10.0,
                    precision: precision_of(step),
                    ..Self::base(Type::Floats, &spec.name, spec.kind.default_value())
                }
            }
            ParamKind::Ints {
                count, min, max, ..
            } => Self {
                hard: Some((*min as f64, *max as f64)),
                count: Some(*count),
                ..Self::base(Type::Ints, &spec.name, spec.kind.default_value())
            },
            ParamKind::Text { capacity, .. } => Self {
                capacity: Some(*capacity),
                ..Self::base(Type::Text, &spec.name, spec.kind.default_value())
            },
        };
        d.description.clone_from(&spec.description);
        if let Some(h) = hint {
            if let Some((lo, hi)) = h.soft {
                // Within the hard range, whatever the hint says.
                d.soft = Some(match d.hard {
                    Some((min, max)) => (lo.max(min), hi.min(max)),
                    None => (lo, hi),
                });
            }
            if let Some(s) = h.step {
                d.step = s;
                d.coarse = s * 10.0;
                d.precision = precision_of(s);
            }
            if let Some(c) = h.coarse {
                d.coarse = c;
            }
            d.unit.clone_from(&h.unit);
            if let Some(s) = h.display_scale {
                d.display_scale = s;
            }
            if let Some(p) = h.precision {
                d.precision = p;
            }
            if let Some(l) = &h.label {
                d.label.clone_from(l);
            }
            d.logarithmic = h.logarithmic;
            d.picker = h.picker;
            d.widget = h.widget;
            d.group.clone_from(&h.group);
        }
        d
    }

    /// The range a write is held to: the soft one unless forced.
    fn range(&self, force: bool) -> Option<(f64, f64)> {
        if force {
            self.hard
        } else {
            self.soft.or(self.hard)
        }
    }
}

/// A value at its path.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Entry {
    pub descriptor: Descriptor,
    pub value: Value,
    /// The store's sequence number when it last changed (0: never).
    pub seq: u64,
    /// Who changed it last; `None` until someone does.
    pub origin: Option<Origin>,
    /// The order it was declared in (a manifest's order).
    pub order: u64,
}

/// What a write asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    To(Value),
    /// So many fine steps (negative: down).
    Step(i64),
    /// So many coarse steps.
    Coarse(i64),
    Reset,
    Top,
    Bottom,
}

/// A write.
#[derive(Clone, Debug, PartialEq)]
pub struct Set {
    pub path: String,
    pub change: Change,
    pub origin: Origin,
    /// Past the soft range, up to the hard one.
    pub force: bool,
    pub gesture: Option<GestureId>,
    /// Only if the value has not changed since this sequence number.
    pub if_seq: Option<u64>,
    /// What the write aims at, in words (the user's note, an AI
    /// proposal's ask): kept on the step it makes.
    pub aim: Option<String>,
}

impl Set {
    pub fn new(path: &str, change: Change, origin: Origin) -> Self {
        Self {
            path: path.into(),
            change,
            origin,
            force: false,
            gesture: None,
            if_seq: None,
            aim: None,
        }
    }

    /// What the write aims at, kept on its step.
    pub fn aim(mut self, aim: &str) -> Self {
        self.aim = Some(aim.into());
        self
    }

    pub fn force(mut self) -> Self {
        self.force = true;
        self
    }

    pub fn gesture(mut self, gesture: GestureId) -> Self {
        self.gesture = Some(gesture);
        self
    }

    pub fn if_seq(mut self, seq: u64) -> Self {
        self.if_seq = Some(seq);
        self
    }
}

/// Which range held a write back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Clamped {
    None,
    Soft,
    Hard,
}

/// What a write did.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Applied {
    pub value: Value,
    pub clamped: Clamped,
    /// The value's sequence number now.
    pub seq: u64,
    /// False when the value was already that.
    pub changed: bool,
}

/// Why a write was refused; each gives the current value.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "refused", rename_all = "snake_case")]
pub enum Refused {
    Unknown {
        path: String,
    },
    Invalid {
        reason: String,
        current: Value,
    },
    /// It changed since the writer read it.
    Stale {
        current: Value,
        seq: u64,
    },
    /// Someone else's gesture holds it.
    Held {
        current: Value,
        by: Origin,
    },
    /// An undo out of order: later steps changed the same values (their
    /// labels), so the group cannot be undone alone.
    Touched {
        since: Vec<String>,
    },
    /// Its node is outside the scope being edited (a sub-workspace).
    OutOfScope {
        node: String,
        scope: String,
        current: Value,
    },
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Unknown { path } => write!(f, "no value at `{path}`"),
            Refused::Invalid { reason, current } => {
                write!(f, "{reason} (the value stays {current:?})")
            }
            Refused::Stale { current, seq } => write!(
                f,
                "it changed since it was read (now {current:?}, sequence {seq})"
            ),
            Refused::Held { current, by } => write!(
                f,
                "a gesture of {by:?} holds it (the value stays {current:?})"
            ),
            Refused::Touched { since } => write!(
                f,
                "later steps changed the same values ({}): undo them first, or together",
                since.join(", ")
            ),
            Refused::OutOfScope {
                node,
                scope,
                current,
            } => write!(
                f,
                "`{node}` is outside the sub-workspace being edited, {scope} (the value stays {current:?})"
            ),
        }
    }
}

/// A value changed.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ParamChanged {
    pub path: String,
    pub old: Value,
    pub new: Value,
    pub origin: Origin,
    pub seq: u64,
}

impl Event for ParamChanged {
    const KIND: &'static str = "helios.values.param_changed";
}

/// What changed in one go, as the change hook hears it
/// ([`Store::on_change`]): a write, an undo or a redo step, a gesture
/// cancelled or ended, a preview shown or left, the history cleared or
/// left for another image.
#[derive(Clone, Debug, PartialEq)]
pub struct Changed {
    /// The paths changed, each once, in the order first changed; none
    /// when only the history moved (a gesture ended, the history cleared
    /// or left).
    pub paths: Vec<String>,
    /// The sequence numbers the writes took, first and last; `None` when
    /// nothing was written (a preview shown or left, the history moved).
    pub seq: Option<(u64, u64)>,
    /// Who wrote, or who made the step; `None` for a preview shown or
    /// left, the history cleared or left.
    pub origin: Option<Origin>,
    /// Whether the undo history moved with it ([`Store::history_rev`]):
    /// a step made, undone or redone, a gesture ended into a step, the
    /// history cleared or left for another image.
    pub history: bool,
    /// Whether it was written inside an open gesture or group (a drag's
    /// frame): not a step yet. What closes it is heard after it, as a
    /// change of its own: the step it ends into, its cancel, or its end
    /// with no step (only transient values written). A host that says
    /// changes per gesture gathers these until then.
    pub gesture: bool,
}

impl Changed {
    /// Whether it changed a path the graph mirrors (`node/…`,
    /// `bypass/…`): the graph shown needs a [`sync`].
    pub fn mirrored(&self) -> bool {
        self.paths.iter().any(|p| preview::mirrored(p))
    }
}

/// The change hook: called under the store's lock, so it must not take
/// the store again.
pub type ChangeHook = Box<dyn Fn(&Changed) + Send>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct GestureId(pub u64);

struct Gesture {
    origin: Origin,
    label: String,
    /// Whether the paths it touched are held against other origins: a
    /// drag holds them, a group of an agent's writes does not.
    holds: bool,
    paths: BTreeSet<String>,
    changes: Vec<(String, Value, Value)>,
    /// Where it began: its step is made there.
    place: Vec<Place>,
    /// What it aims at, in words: see [`Store::aim`].
    aim: Option<String>,
}

/// A place of the context stack (the library, the darkroom on an image,
/// a sub-workspace): its frame and the frame's payload, as the interface's
/// stack names them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub frame: String,
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub payload: serde_json::Value,
}

/// The nodes being edited (a sub-workspace entered): writes to other
/// nodes are refused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Scope {
    /// What it is called, as a refusal says it (the sub-workspace's name).
    pub name: String,
    /// The nodes in it, as the network names them; a node named holds its
    /// inner nodes too (`retouch` holds `retouch.mask`).
    pub nodes: Vec<String>,
}

impl Scope {
    /// Whether a node is in the scope, itself or inside one of its nodes.
    pub fn holds(&self, node: &str) -> bool {
        self.nodes.iter().any(|n| {
            node == n
                || node
                    .strip_prefix(n.as_str())
                    .is_some_and(|rest| rest.starts_with('.'))
        })
    }
}

/// The node a value's path is about: `node/<node>/<param>` and
/// `bypass/<node>`; `None` for every other path.
pub fn node_of(path: &str) -> Option<&str> {
    if let Some(rest) = path.strip_prefix("node/") {
        return rest.rsplit_once('/').map(|(node, _)| node);
    }
    path.strip_prefix(graph::BYPASS)
}

/// One undo step.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Step {
    /// Unique within the store, given when the step is made and kept
    /// while it is undone and redone; never 0 (0 is "before the first
    /// step").
    pub id: u64,
    pub label: String,
    pub origin: Origin,
    /// Path, old value, new value, in the order written.
    pub changes: Vec<(String, Value, Value)>,
    /// The place of the context stack it was made in, root first; empty
    /// at the root or without a stack.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub place: Vec<Place>,
    /// The request it was made under (an agent's tool call, or the
    /// request id the agent gave), if any: see [`Store::begin_request`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<u64>,
    /// What it aimed at, in words (the user's note, an AI proposal's
    /// ask); none for a plain move.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aim: Option<String>,
}

impl Step {
    /// The one module (node) it changed, its values or its bypass; none
    /// when it changed several, or a value of no module.
    pub fn module(&self) -> Option<&str> {
        let mut nodes = self.changes.iter().map(|(p, _, _)| node_of(p));
        let first = nodes.next()??;
        nodes.all(|n| n == Some(first)).then_some(first)
    }

    /// Whether it changed `path`.
    pub fn touches(&self, path: &str) -> bool {
        self.changes.iter().any(|(p, _, _)| p == path)
    }

    /// The paths it changed, each once, in the order first written.
    pub fn paths(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for (p, _, _) in &self.changes {
            if !out.contains(&p.as_str()) {
                out.push(p);
            }
        }
        out
    }
}

/// An origin's request open on the store (see [`Store::begin_request`]).
struct Request {
    origin: Origin,
    group: u64,
    /// The name the origin gave, which labels the group's steps.
    label: Option<String>,
    /// Whether a step joined the group while it was open.
    stepped: bool,
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "its flags (replayed, amend, open_gesture, amended) are independent states of the history, not one mode spread over several bools"
)]
#[derive(Default)]
pub struct Store {
    entries: BTreeMap<String, Entry>,
    seq: u64,
    bus: Option<Arc<Bus>>,
    gestures: BTreeMap<GestureId, Gesture>,
    next_gesture: u64,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// `node/…` and `bypass/…` paths changed since the graph was last
    /// synced.
    dirty: BTreeSet<String>,
    /// Steps committed so far, and what the last one was.
    committed: u64,
    last_committed: String,
    /// Who made the last committed step (who undid or redid, for an undo
    /// or a redo).
    last_origin: Option<Origin>,
    /// Moves on with every change of the undo or redo steps.
    history_rev: u64,
    /// The last committed step was an undo or a redo.
    replayed: bool,
    /// The place new steps are made in.
    place: Vec<Place>,
    /// The request open, if one is.
    request: Option<Request>,
    /// The last group number given.
    next_group: u64,
    /// The last step id given.
    next_step: u64,
    /// The redo lists new steps dropped, oldest first: kept so a jump
    /// reaches them.
    replaced: Vec<points::Branch>,
    /// Whose history `undo`, `redo` and `replaced` hold now (the image's,
    /// but while [`Store::in_history`] walks the workspace's).
    active: HistoryScope,
    /// The other history scopes' lines, parked meanwhile.
    parked: history_scope::Lines,
    /// The image lines parked when another image opened, by image, the
    /// one left last at the back ([`Store::park_image`]).
    images: image_lines::Images,
    /// The groups named by their origin (a request id an agent gives),
    /// by origin and name.
    named: BTreeMap<(String, String), u64>,
    /// The nodes that may be written, when a scope is set.
    scope: Option<Scope>,
    /// The values the graph shows in place of the store's own, while a
    /// point of the history is previewed.
    preview: BTreeMap<String, Value>,
    /// Hears each change in one go ([`Store::on_change`]).
    hook: Option<ChangeHook>,
    /// The change being made, heard by the hook when it is whole.
    changing: Option<Changed>,
    /// Whether a step on the image's line amends the open step of the
    /// same module ([`Store::set_amend`]).
    amend: bool,
    /// The image's step still open to amends, by id: the last one, made
    /// by one module and not sealed since ([`Store::seal`]).
    open_step: Option<u64>,
    /// The open step came from a gesture or a group (a drag, held
    /// arrows, an aim), not from a plain write.
    open_gesture: bool,
    /// The last committed step amended the open one.
    amended: bool,
    /// The committed count when the open step was made.
    open_since: u64,
}

fn clamp(v: f64, range: Option<(f64, f64)>, soft: bool) -> (f64, Clamped) {
    match range {
        Some((lo, hi)) if v < lo || v > hi => (
            v.clamp(lo, hi),
            if soft { Clamped::Soft } else { Clamped::Hard },
        ),
        _ => (v, Clamped::None),
    }
}

impl Store {
    pub fn new() -> Self {
        Self::default()
    }

    /// Announces every change on `bus`.
    pub fn with_bus(mut self, bus: Arc<Bus>) -> Self {
        self.bus = Some(bus);
        self
    }

    /// Calls `hook` after each change, in one go ([`Changed`]): one call
    /// per write, per undo or redo step, per gesture cancelled or ended
    /// (into a step, or with no step when it wrote only transient
    /// values), per preview shown or left, per history cleared or left
    /// for another image; none for a write that changed nothing. A write
    /// inside a gesture says so ([`Changed::gesture`]). It
    /// replaces the hook set before. Called under the store's lock: the
    /// hook must not take the store again.
    pub fn on_change(&mut self, hook: impl Fn(&Changed) + Send + 'static) {
        self.hook = Some(Box::new(hook));
    }

    /// Marks the change being made as one that moved the history (when a
    /// hook is set): heard at the next [`Store::announce`].
    fn history_moved(&mut self, origin: Option<&Origin>) {
        if self.hook.is_some() {
            self.changing
                .get_or_insert_with(|| Changed {
                    paths: Vec::new(),
                    seq: None,
                    origin: origin.cloned(),
                    history: false,
                    gesture: false,
                })
                .history = true;
        }
    }

    /// The change made, heard by the hook (when one is set).
    fn announce(&mut self) {
        if let Some(changed) = self.changing.take()
            && let Some(hook) = &self.hook
        {
            hook(&changed);
        }
    }

    /// Declares a path at its default value.
    pub fn declare(&mut self, path: &str, descriptor: Descriptor) {
        let value = descriptor.default.clone();
        self.declare_with(path, descriptor, value);
    }

    /// Declares a path at a value (a node's current parameter).
    pub fn declare_with(&mut self, path: &str, descriptor: Descriptor, value: Value) {
        let order = self
            .entries
            .get(path)
            .map_or(self.entries.len() as u64, |e| e.order);
        self.entries.insert(
            path.into(),
            Entry {
                descriptor,
                value,
                seq: 0,
                origin: None,
                order,
            },
        );
    }

    pub fn get(&self, path: &str) -> Option<&Entry> {
        self.entries.get(path)
    }

    /// The paths under a prefix (`node/exposure/`), in order.
    pub fn list(&self, prefix: &str) -> Vec<(&str, &Entry)> {
        self.entries
            .range(prefix.to_string()..)
            .take_while(|(p, _)| p.starts_with(prefix))
            .map(|(p, e)| (p.as_str(), e))
            .collect()
    }

    /// The store's sequence number: the last change's.
    pub fn seq(&self) -> u64 {
        self.seq
    }

    /// What a change makes of the value, before ranges are checked.
    fn target(entry: &Entry, set: &Set) -> Result<(Value, Clamped), String> {
        let d = &entry.descriptor;
        let range = d.range(set.force);
        let soft = !set.force && d.soft.is_some();
        let number = |v: f64| -> Result<(Value, Clamped), String> {
            if !v.is_finite() {
                return Err(format!("{v} is not a number"));
            }
            let (v, c) = clamp(v, range, soft);
            Ok(match d.ty {
                Type::Int => (Value::Int(v.round() as i64), c),
                _ => (Value::Float(v), c),
            })
        };
        let current = entry.value.as_f64();
        match (&set.change, d.ty) {
            (Change::Reset, _) => Ok((d.default.clone(), Clamped::None)),
            (Change::To(Value::Float(v)), Type::Float | Type::Int) => number(*v),
            (Change::To(Value::Int(v)), Type::Float | Type::Int) => number(*v as f64),
            (Change::To(Value::List(v)), Type::Floats) => {
                if let Some(n) = d.count
                    && v.len() > n as usize
                {
                    return Err(format!("{} values, at most {n}", v.len()));
                }
                let mut clamped = Clamped::None;
                let mut out = Vec::with_capacity(v.len());
                for x in v {
                    if !x.is_finite() {
                        return Err(format!("{x} is not a number"));
                    }
                    let (x, c) = clamp(*x, d.hard, false);
                    if c != Clamped::None {
                        clamped = c;
                    }
                    out.push(x);
                }
                Ok((Value::List(out), clamped))
            }
            (Change::To(Value::Ints(v)), Type::Ints) => {
                if let Some(n) = d.count
                    && v.len() > n as usize
                {
                    return Err(format!("{} values, at most {n}", v.len()));
                }
                let mut clamped = Clamped::None;
                let out = v
                    .iter()
                    .map(|x| {
                        let (x, c) = clamp(*x as f64, d.hard, false);
                        if c != Clamped::None {
                            clamped = c;
                        }
                        x as i64
                    })
                    .collect();
                Ok((Value::Ints(out), clamped))
            }
            (Change::To(Value::Bool(b)), Type::Bool) => Ok((Value::Bool(*b), Clamped::None)),
            (Change::To(Value::Choice(c)), Type::Choice) => {
                if d.choices.contains(c) {
                    Ok((Value::Choice(c.clone()), Clamped::None))
                } else {
                    Err(format!("`{c}` is not one of {}", d.choices.join(", ")))
                }
            }
            (Change::To(Value::Text(t)), Type::Text) => match d.capacity {
                Some(n) if t.len() > n as usize => Err(format!("{} bytes, at most {n}", t.len())),
                _ => Ok((Value::Text(t.clone()), Clamped::None)),
            },
            (Change::To(v), _) => Err(format!("{v:?} is not a {:?}", d.ty)),
            (Change::Step(n) | Change::Coarse(n), Type::Float | Type::Int) => {
                let step = if matches!(set.change, Change::Coarse(_)) {
                    d.coarse
                } else {
                    d.step
                };
                number(current.unwrap_or(0.0) + *n as f64 * step)
            }
            (Change::Step(n) | Change::Coarse(n), Type::Bool) => {
                let b = entry.value.as_bool().unwrap_or(false);
                Ok((Value::Bool(b ^ (n % 2 != 0)), Clamped::None))
            }
            (Change::Step(n) | Change::Coarse(n), Type::Choice) => {
                let at = entry
                    .value
                    .as_choice()
                    .and_then(|c| d.choices.iter().position(|o| o == c))
                    .unwrap_or(0) as i64;
                let last = d.choices.len() as i64 - 1;
                let to = at + n;
                let clamped = if to < 0 || to > last {
                    Clamped::Hard
                } else {
                    Clamped::None
                };
                Ok((
                    Value::Choice(d.choices[to.clamp(0, last.max(0)) as usize].clone()),
                    clamped,
                ))
            }
            (Change::Top | Change::Bottom, Type::Float | Type::Int) => {
                let (lo, hi) = range.ok_or("no range to go to the end of")?;
                number(if set.change == Change::Top { hi } else { lo })
            }
            (Change::Top | Change::Bottom, Type::Bool) => {
                Ok((Value::Bool(set.change == Change::Top), Clamped::None))
            }
            (Change::Top | Change::Bottom, Type::Choice) => {
                let c = if set.change == Change::Top {
                    d.choices.last()
                } else {
                    d.choices.first()
                };
                Ok((Value::Choice(c.cloned().unwrap_or_default()), Clamped::None))
            }
            (_, ty) => Err(format!("a {ty:?} cannot be stepped")),
        }
    }

    /// The origin of the gesture holding a path, if one does: a widget
    /// shows it, an agent knows to wait.
    pub fn held_by(&self, path: &str) -> Option<&Origin> {
        self.gestures
            .values()
            .find(|g| g.holds && g.paths.contains(path))
            .map(|g| &g.origin)
    }

    /// Who holds a path against `origin`, if anyone.
    fn holder(&self, path: &str, origin: &Origin, gesture: Option<GestureId>) -> Option<&Origin> {
        self.gestures
            .iter()
            .find(|(id, g)| {
                g.holds && Some(**id) != gesture && g.origin != *origin && g.paths.contains(path)
            })
            .map(|(_, g)| &g.origin)
    }

    /// Writes a value already checked; announces it.
    fn write(&mut self, path: &str, value: Value, origin: &Origin) -> (Value, u64) {
        self.seq += 1;
        let seq = self.seq;
        let entry = self.entries.get_mut(path).expect("a declared path");
        let old = std::mem::replace(&mut entry.value, value.clone());
        entry.seq = seq;
        entry.origin = Some(origin.clone());
        if path.starts_with("node/") || path.starts_with(graph::BYPASS) {
            self.dirty.insert(path.into());
        }
        // A write shows through a preview.
        self.preview.remove(path);
        if self.hook.is_some() {
            let changing = self.changing.get_or_insert_with(|| Changed {
                paths: Vec::new(),
                seq: None,
                origin: Some(origin.clone()),
                history: false,
                gesture: false,
            });
            if !changing.paths.iter().any(|p| p == path) {
                changing.paths.push(path.into());
            }
            changing.seq = Some(changing.seq.map_or((seq, seq), |(first, _)| (first, seq)));
        }
        if let Some(bus) = &self.bus {
            let event = ParamChanged {
                path: path.into(),
                old: old.clone(),
                new: value,
                origin: origin.clone(),
                seq,
            };
            bus.publish("values", None, &event);
        }
        (old, seq)
    }

    /// Applies a write.
    pub fn set(&mut self, set: Set) -> Result<Applied, Refused> {
        let entry = self
            .entries
            .get(&set.path)
            .ok_or_else(|| Refused::Unknown {
                path: set.path.clone(),
            })?;
        let current = entry.value.clone();
        let transient = entry.descriptor.transient;
        if let Some(seq) = set.if_seq
            && entry.seq != seq
        {
            return Err(Refused::Stale {
                current,
                seq: entry.seq,
            });
        }
        if let Some(by) = self.holder(&set.path, &set.origin, set.gesture) {
            return Err(Refused::Held {
                current,
                by: by.clone(),
            });
        }
        if let (Some(scope), Some(node)) = (&self.scope, node_of(&set.path))
            && !scope.holds(node)
        {
            return Err(Refused::OutOfScope {
                node: node.into(),
                scope: scope.name.clone(),
                current,
            });
        }
        if let Some(g) = set.gesture
            && !self.gestures.contains_key(&g)
        {
            return Err(Refused::Invalid {
                reason: format!("no gesture {}", g.0),
                current,
            });
        }
        let (value, clamped) = Self::target(entry, &set).map_err(|reason| Refused::Invalid {
            reason,
            current: current.clone(),
        })?;
        if value == current {
            return Ok(Applied {
                value,
                clamped,
                seq: entry.seq,
                changed: false,
            });
        }
        let (old, seq) = self.write(&set.path, value.clone(), &set.origin);
        let change = (set.path.clone(), old, value.clone());
        match set.gesture.and_then(|g| self.gestures.get_mut(&g)) {
            Some(g) => {
                if let Some(changing) = &mut self.changing {
                    changing.gesture = true;
                }
                g.paths.insert(set.path.clone());
                if !transient {
                    g.changes.push(change);
                }
            }
            None if transient => {}
            None => self.push_step(
                Step {
                    id: 0,
                    label: format!("set {}", set.path),
                    origin: set.origin,
                    changes: vec![change],
                    place: self.place.clone(),
                    group: None,
                    aim: set.aim,
                },
                false,
            ),
        }
        self.announce();
        Ok(Applied {
            value,
            clamped,
            seq,
            changed: true,
        })
    }

    /// Pushes `step`, made by a gesture or a group when `gesture` is set.
    fn push_step(&mut self, mut step: Step, gesture: bool) {
        if let Some(r) = self.request.as_mut().filter(|r| r.origin == step.origin) {
            r.stepped = true;
            step.group = Some(r.group);
            if let Some(l) = &r.label {
                step.label.clone_from(l);
            }
        } else if matches!(step.origin, Origin::Agent(_)) {
            // An agent's step outside a request is a group of its own, so
            // it can be undone alone too.
            self.next_group += 1;
            step.group = Some(self.next_group);
        }
        // The step goes on its own scope's line (the workspace's for a
        // graph edit, the image's for the rest).
        let scope = step.history_scope();
        let amends = self.amend && scope == HistoryScope::Image;
        self.in_history(scope, |s| s.push_on_line(step, amends, gesture));
    }

    /// Pushes `step` on the line held now. With `amends` (the image's
    /// line, amends on), a step of one module amends the open step when
    /// it is that module's and the same origin's, and stays open itself;
    /// a step of several modules, or of a group, is sealed at once. A
    /// gesture's step (`gesture`: a drag, an aim) amends only a step of
    /// the same gesture (same label), and a plain write only a plain
    /// write; and only a step with the same aim (the why it was given).
    /// Each keeps its own label and reason, so a drag after a write is
    /// still "drag exposure" and undoes alone.
    fn push_on_line(&mut self, mut step: Step, amends: bool, gesture: bool) {
        let module = if amends && step.group.is_none() {
            step.module().map(String::from)
        } else {
            None
        };
        let open = self.open_step;
        let open_gesture = self.open_gesture;
        self.commit(step.label.clone(), &step.origin);
        self.drop_redo();
        match self.undo.last_mut() {
            // A group's steps that follow each other are one step.
            Some(last)
                if step.group.is_some()
                    && last.group == step.group
                    && last.origin == step.origin =>
            {
                last.changes.append(&mut step.changes);
            }
            // The same module's change amends the open step.
            Some(last)
                if module.is_some()
                    && open == Some(last.id)
                    && last.origin == step.origin
                    && last.module() == module.as_deref()
                    && open_gesture == gesture
                    && last.aim == step.aim
                    && (!gesture || last.label == step.label) =>
            {
                last.changes.append(&mut step.changes);
                self.amended = true;
                self.open_step = open;
                self.open_gesture = open_gesture;
            }
            _ => {
                self.next_step += 1;
                step.id = self.next_step;
                if module.is_some() {
                    self.open_step = Some(step.id);
                    self.open_gesture = gesture;
                    self.open_since = self.committed;
                }
                self.undo.push(step);
            }
        }
    }

    /// Turns amends on or off (off by default): with them on, the
    /// image's steps follow darktable's rule, where successive changes to
    /// the same module amend the open step until it is sealed
    /// ([`Store::seal`]). Another module, a step of several modules, an
    /// undo, a redo or a jump, the image leaving and any step of another
    /// line seal it.
    pub fn set_amend(&mut self, on: bool) {
        self.amend = on;
        self.open_step = None;
    }

    /// Seals the open step (an explicit Commit, the focus leaving the
    /// photo): the next change, even to the same module, is a step of its
    /// own. Returns whether a step was open.
    pub fn seal(&mut self) -> bool {
        self.open_step.take().is_some()
    }

    /// The step open to amends, by id, if one is.
    pub fn open_step(&self) -> Option<u64> {
        self.open_step
    }

    /// Whether the last committed step amended the open step rather than
    /// making one of its own: a host that saves a version per step marks
    /// it so.
    pub fn last_amended(&self) -> bool {
        self.amended
    }

    /// When the last committed step amended the open one: the committed
    /// count at which that step was made. A host that saved the edit at
    /// that count or later marks its next version an amend; one that did
    /// not saves a step of its own.
    pub fn amended_since(&self) -> Option<u64> {
        self.amended.then_some(self.open_since)
    }

    /// Opens `origin`'s request (an agent's tool call): until
    /// [`Store::end_request`], every step `origin` makes (a write, a
    /// gesture's or a group's end) joins the request's group, and the
    /// group's steps that follow each other are one undo step, under the
    /// first one's label. A `name` (a request id the origin gives) names
    /// the group and labels its steps: requests of the same origin and
    /// name share it, so several calls make one step while nothing else
    /// comes between. Steps of other origins made meanwhile stay their
    /// own. Returns the group's number. A request already open is ended
    /// first.
    pub fn begin_request(&mut self, origin: Origin, name: Option<&str>) -> u64 {
        self.end_request();
        let key = name.map(|n| (format!("{origin:?}"), n.to_string()));
        let group = if let Some(g) = key.as_ref().and_then(|k| self.named.get(k)) {
            *g
        } else {
            self.next_group += 1;
            if let Some(k) = key {
                self.named.insert(k, self.next_group);
            }
            self.next_group
        };
        self.request = Some(Request {
            origin,
            group,
            label: name.map(String::from),
            stepped: false,
        });
        group
    }

    /// Ends the request open: its group's number, when a step joined it.
    pub fn end_request(&mut self) -> Option<u64> {
        self.request
            .take()
            .and_then(|r| r.stepped.then_some(r.group))
    }

    /// How many values the steps of `group` still undoable changed.
    pub fn group_size(&self, group: u64) -> usize {
        let mut paths: BTreeSet<&str> = BTreeSet::new();
        for s in self.undo.iter().filter(|s| s.group == Some(group)) {
            paths.extend(s.paths());
        }
        paths.len()
    }

    fn commit(&mut self, label: String, origin: &Origin) {
        // Any step seals the open one; an amend opens it again.
        self.open_step = None;
        self.amended = false;
        self.committed += 1;
        self.history_rev += 1;
        self.history_moved(Some(origin));
        self.last_committed = label;
        self.last_origin = Some(origin.clone());
        self.replayed = false;
    }

    /// Whether the last committed step was an undo or a redo (a jump in
    /// the history included): the values it wrote are the history's.
    pub fn last_replayed(&self) -> bool {
        self.replayed
    }

    /// Who made the last committed step: the writer, the gesture's or the
    /// group's origin, or who asked for the undo or the redo.
    pub fn last_origin(&self) -> Option<&Origin> {
        self.last_origin.as_ref()
    }

    /// Forgets every undo and redo step, the workspace's too (another
    /// image opening keeps those: [`Store::leave_image`]). Values,
    /// gestures and the committed count stay.
    pub fn clear_history(&mut self) {
        self.open_step = None;
        self.undo.clear();
        self.redo.clear();
        self.replaced.clear();
        self.parked = history_scope::Lines::default();
        self.named.clear();
        self.preview.clear();
        self.history_rev += 1;
        self.history_moved(None);
        self.announce();
    }

    /// The history's revision: it moves on with every change of the undo
    /// or redo steps (a step, an undo, a redo, the history cleared).
    pub fn history_rev(&self) -> u64 {
        self.history_rev
    }

    /// How many steps were committed: a write outside a gesture, the end
    /// of a gesture or a group that changed something, an undo, a redo.
    /// A host that keeps the edit saves it when this moves.
    pub fn committed(&self) -> u64 {
        self.committed
    }

    /// What the last committed step was: its label, or `undo <label>`,
    /// `redo <label>`.
    pub fn last_committed(&self) -> &str {
        &self.last_committed
    }

    /// Whether an open gesture or group has changed values that are not
    /// committed yet (a drag in progress).
    pub fn uncommitted(&self) -> bool {
        self.gestures.values().any(|g| !g.changes.is_empty())
    }

    /// The open gesture with changes, by label, if there is one.
    pub fn open_gesture(&self) -> Option<&str> {
        self.gestures
            .values()
            .find(|g| !g.changes.is_empty())
            .map(|g| g.label.as_str())
    }

    /// Who [`Store::open_gesture`] belongs to.
    pub fn open_gesture_origin(&self) -> Option<&Origin> {
        self.gestures
            .values()
            .find(|g| !g.changes.is_empty())
            .map(|g| &g.origin)
    }

    fn open(&mut self, origin: Origin, label: &str, holds: bool) -> GestureId {
        self.next_gesture += 1;
        let id = GestureId(self.next_gesture);
        self.gestures.insert(
            id,
            Gesture {
                origin,
                label: label.into(),
                holds,
                paths: BTreeSet::new(),
                changes: Vec::new(),
                place: self.place.clone(),
                aim: None,
            },
        );
        id
    }

    /// The place of the context stack new steps are made in, root first
    /// (the interface follows its stack). A gesture or a group keeps the
    /// place it began in.
    pub fn set_place(&mut self, place: Vec<Place>) {
        self.place = place;
    }

    /// The place new steps are made in.
    pub fn place(&self) -> &[Place] {
        &self.place
    }

    /// Limits writes to a node's values (`node/…`, `bypass/…`) to the
    /// nodes of `scope` (a sub-workspace entered), or lifts the limit.
    /// Other values, and undo and redo, are not limited.
    pub fn set_scope(&mut self, scope: Option<Scope>) {
        self.scope = scope;
    }

    /// The scope writes are limited to, if any.
    pub fn scope(&self) -> Option<&Scope> {
        self.scope.as_ref()
    }

    /// Whether a node's values may be written: no scope is set, or the
    /// node is in it.
    pub fn in_scope(&self, node: &str) -> bool {
        self.scope.as_ref().is_none_or(|s| s.holds(node))
    }

    /// Starts a gesture (a drag): its writes are one undo step, and the
    /// paths it touches are held against other origins until it ends.
    pub fn begin_gesture(&mut self, origin: Origin, label: &str) -> GestureId {
        self.open(origin, label, true)
    }

    /// Starts a group: its writes are one undo step, nothing is held.
    pub fn begin_group(&mut self, origin: Origin, label: &str) -> GestureId {
        self.open(origin, label, false)
    }

    /// Says what an open gesture or group aims at, in words: its step
    /// keeps them. Nothing for a gesture already ended.
    pub fn aim(&mut self, id: GestureId, aim: &str) {
        if let Some(g) = self.gestures.get_mut(&id) {
            g.aim = Some(aim.into());
        }
    }

    /// Ends a gesture or a group; what it changed becomes one undo step.
    pub fn end(&mut self, id: GestureId) {
        let Some(g) = self.gestures.remove(&id) else {
            return;
        };
        if !g.changes.is_empty() {
            self.push_step(
                Step {
                    id: 0,
                    label: g.label,
                    origin: g.origin,
                    changes: g.changes,
                    place: g.place,
                    group: None,
                    aim: g.aim,
                },
                true,
            );
            // Its writes were heard one by one; the step it became is
            // heard now.
            self.announce();
        } else if !g.paths.is_empty() && self.hook.is_some() {
            // Only transient values written (the view moved): no step, its
            // end heard all the same, so its writes are closed.
            self.changing = Some(Changed {
                paths: Vec::new(),
                seq: None,
                origin: Some(g.origin),
                history: false,
                gesture: false,
            });
            self.announce();
        }
    }

    /// Cancels a gesture or a group (Escape during a drag): every value it
    /// changed is put back as it was before it began, announced like any
    /// write, and nothing becomes an undo step. Returns how many values
    /// were put back.
    pub fn cancel(&mut self, id: GestureId) -> usize {
        let Some(g) = self.gestures.remove(&id) else {
            return 0;
        };
        // The first old value of each path is what it was before.
        let mut before: Vec<(String, Value)> = Vec::new();
        for (path, old, _) in g.changes {
            if !before.iter().any(|(p, _)| *p == path) {
                before.push((path, old));
            }
        }
        let mut n = 0;
        for (path, value) in before {
            if self.entries.get(&path).is_some_and(|e| e.value != value) {
                self.write(&path, value, &g.origin);
                n += 1;
            }
        }
        self.announce();
        n
    }

    /// The undo steps, oldest first.
    pub fn undo_steps(&self) -> &[Step] {
        &self.undo
    }

    /// The redo steps, oldest first: the next redo is the last.
    pub fn redo_steps(&self) -> &[Step] {
        &self.redo
    }

    /// Puts back the values a step changed, as a write by `origin`.
    fn replay(&mut self, step: &Step, origin: &Origin, back: bool) -> Result<(), Refused> {
        let changes: Vec<(String, Value)> = if back {
            step.changes
                .iter()
                .rev()
                .map(|(p, old, _)| (p.clone(), old.clone()))
                .collect()
        } else {
            step.changes
                .iter()
                .map(|(p, _, new)| (p.clone(), new.clone()))
                .collect()
        };
        for (path, _) in &changes {
            let current = self
                .entries
                .get(path)
                .map(|e| e.value.clone())
                .ok_or_else(|| Refused::Unknown { path: path.clone() })?;
            if let Some(by) = self.holder(path, origin, None) {
                return Err(Refused::Held {
                    current,
                    by: by.clone(),
                });
            }
        }
        for (path, value) in changes {
            if self.entries[&path].value != value {
                self.write(&path, value, origin);
            }
        }
        Ok(())
    }

    /// Undoes the last step; its label, or `None` when there is none.
    pub fn undo(&mut self, origin: &Origin) -> Result<Option<String>, Refused> {
        let Some(step) = self.undo.pop() else {
            return Ok(None);
        };
        if let Err(e) = self.replay(&step, origin, true) {
            self.undo.push(step);
            return Err(e);
        }
        let label = step.label.clone();
        self.commit(format!("undo {label}"), origin);
        self.replayed = true;
        self.redo.push(step);
        self.announce();
        Ok(Some(label))
    }

    /// Redoes the last undone step.
    pub fn redo(&mut self, origin: &Origin) -> Result<Option<String>, Refused> {
        let Some(step) = self.redo.pop() else {
            return Ok(None);
        };
        if let Err(e) = self.replay(&step, origin, false) {
            self.redo.push(step);
            return Err(e);
        }
        let label = step.label.clone();
        self.commit(format!("redo {label}"), origin);
        self.replayed = true;
        self.undo.push(step);
        self.announce();
        Ok(Some(label))
    }

    /// Whether the steps of `group` can be undone alone, now, by
    /// `origin`: their places in [`Store::undo_steps`], oldest first
    /// (none: no step of the group is left to undo). Refused when a later
    /// step outside the group changed one of its values (with those
    /// steps' labels), or when a gesture of another origin holds one.
    pub fn check_undo_group(&self, group: u64, origin: &Origin) -> Result<Vec<usize>, Refused> {
        let at: Vec<usize> = (0..self.undo.len())
            .filter(|i| self.undo[*i].group == Some(group))
            .collect();
        self.check_alone(&at, Some(group), origin)?;
        Ok(at)
    }

    /// Whether the undo steps at `at` (their places, oldest first) can be
    /// undone alone: no later step (outside `group`, when given) changed
    /// one of their values, and no gesture of another origin holds one.
    fn check_alone(
        &self,
        at: &[usize],
        group: Option<u64>,
        origin: &Origin,
    ) -> Result<(), Refused> {
        let Some(&first) = at.first() else {
            return Ok(());
        };
        let mut since: Vec<String> = Vec::new();
        for later in &self.undo[first + 1..] {
            if group.is_some() && later.group == group {
                continue;
            }
            let touched = at.iter().any(|i| {
                self.undo[*i]
                    .changes
                    .iter()
                    .any(|(p, _, _)| later.touches(p))
            });
            if touched && !since.contains(&later.label) {
                since.push(later.label.clone());
            }
        }
        if !since.is_empty() {
            return Err(Refused::Touched { since });
        }
        for i in at {
            for (path, _, _) in &self.undo[*i].changes {
                let current = self
                    .entries
                    .get(path)
                    .map(|e| e.value.clone())
                    .ok_or_else(|| Refused::Unknown { path: path.clone() })?;
                if let Some(by) = self.holder(path, origin, None) {
                    return Err(Refused::Held {
                        current,
                        by: by.clone(),
                    });
                }
            }
        }
        Ok(())
    }

    /// Undoes the steps of `group` alone, newest first, even under later
    /// steps (VS Code's rule for a workspace edit), when
    /// [`Store::check_undo_group`] allows it. Each step undone goes on the
    /// redo list, so a redo makes it again. Returns the label undone,
    /// `None` when no step of the group is left to undo.
    pub fn undo_group(&mut self, group: u64, origin: &Origin) -> Result<Option<String>, Refused> {
        let at = self.check_undo_group(group, origin)?;
        let mut label = None;
        for i in at.into_iter().rev() {
            let step = self.undo.remove(i);
            if let Err(e) = self.replay(&step, origin, true) {
                self.undo.insert(i, step);
                // The steps undone before it are heard.
                self.announce();
                return Err(e);
            }
            self.commit(format!("undo {}", step.label), origin);
            self.replayed = true;
            label = Some(step.label.clone());
            self.redo.push(step);
            // One change per step undone.
            self.announce();
        }
        Ok(label)
    }

    /// The group of the newest undoable step an agent made (`agent`:
    /// that one only); every agent's step has one.
    pub fn last_agent_group(&self, agent: Option<&str>) -> Option<u64> {
        self.undo
            .iter()
            .rev()
            .find(|s| match (&s.origin, agent) {
                (Origin::Agent(a), Some(want)) => a == want,
                (Origin::Agent(_), None) => true,
                _ => false,
            })
            .and_then(|s| s.group)
    }

    /// The `node/…` paths changed since the last call, for [`sync`].
    pub fn take_dirty(&mut self) -> Vec<String> {
        std::mem::take(&mut self.dirty).into_iter().collect()
    }
}
