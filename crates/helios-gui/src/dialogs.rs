//! What panels, widgets and plugins ask the shell for: confirmations,
//! forms, pickers, menus and notices. They never draw a window, a popup or
//! a menu of their own: they ask the shell (`Shell::confirm`,
//! `Shell::form`, `Shell::pick`, `Shell::notify`, or [`request`] from
//! inside a panel), and a test fails if one does (`tests/it/normalized.rs`).
//!
//! The shell hands them to egui-pop's components (its dialogs, toasts and
//! menus, `egui_pop::api`), which draw them from the theme's tokens. Every
//! open dialog is also data: `dialog.current` describes it and
//! `dialog.answer` answers it, so an agent sees and answers what a human
//! would, its origin recorded like any write.
//!
//! The rules each kind follows are in `docs/gui.md`, "Windows, dialogs and
//! menus".

use egui::Id;
use egui_pop::model::values as pop;
use helios_core::Value;
use helios_values::{Descriptor, PathKind, Type};
use serde::Serialize;
use serde_json::Value as Json;

/// How much a notice matters.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Info,
    Warning,
    Error,
}

/// A notice: shown in the status bar and, unless it is plain information,
/// as a toast. It never takes the focus.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Notice {
    pub level: Level,
    /// In the interface's language.
    pub text: String,
    /// Its catalogue key; empty for text that has none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub key: String,
    /// A command offered with it (`(label, command id)`).
    pub action: Option<(String, String)>,
    /// When it was shown, in the GUI's seconds.
    #[serde(skip)]
    pub at: f64,
    /// What went wrong, for a failure: its "Details" action opens it as an
    /// error dialog whose Copy button gives a bug report.
    #[serde(skip)]
    pub report: Option<crate::report::Context>,
    /// A failure's id ([`crate::notices::next_failure`]): what its "Bug
    /// report" action names.
    #[serde(skip)]
    pub failure: Option<u64>,
}

/// A question before an action: the action is named by its verb, never
/// "OK".
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Confirm {
    pub title: String,
    /// The consequences, in one line.
    pub detail: String,
    /// The primary button: "Delete 3 images".
    pub verb: String,
    /// Destructive: the danger style, and the focus starts on Cancel.
    pub danger: bool,
    /// What the primary action runs.
    pub command: String,
    pub args: Json,
}

/// One field of a form, typed by a value descriptor.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Field {
    pub key: String,
    pub descriptor: Descriptor,
    pub value: Value,
}

/// A form: fields from descriptors, the standard footer.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Form {
    pub title: String,
    pub fields: Vec<Field>,
    pub verb: String,
    /// Run with `{ key: value, … }`.
    pub command: String,
}

/// One choice of a picker.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Choice {
    /// What the command receives.
    pub value: String,
    pub label: String,
    pub detail: Option<String>,
}

/// A list to choose from.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Picker {
    pub title: String,
    pub choices: Vec<Choice>,
    /// Run with `{ arg: value }`.
    pub command: String,
    pub arg: String,
}

/// Information to read, closed by its one button ("About Helios").
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Info {
    pub title: String,
    pub lines: Vec<String>,
}

/// A menu entry: a command, never anything else.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum MenuItem {
    /// A command run with `args`; `label`, when given, is what the row
    /// says (the command's title else); `enabled: false` greys it, as a
    /// command that does not apply is (an offline folder's "Show in file
    /// manager").
    Command {
        id: String,
        args: Json,
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        enabled: bool,
    },
    Separator,
    Submenu {
        label: String,
        items: Vec<MenuItem>,
    },
}

impl MenuItem {
    pub fn command(id: &str) -> Self {
        Self::run(id, Json::Null)
    }

    /// A command with its arguments.
    pub fn run(id: &str, args: Json) -> Self {
        MenuItem::Command {
            id: id.into(),
            args,
            label: None,
            enabled: true,
        }
    }

    /// What the row says, in place of the command's title.
    #[must_use]
    pub fn labeled(mut self, text: impl Into<String>) -> Self {
        if let MenuItem::Command { label, .. } = &mut self {
            *label = Some(text.into());
        }
        self
    }

    /// Greyed when `on` is false.
    #[must_use]
    pub fn enabled(mut self, on: bool) -> Self {
        if let MenuItem::Command { enabled, .. } = &mut self {
            *enabled = on;
        }
        self
    }
}

/// What a panel asks the shell for, from inside its content.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Confirm(Confirm),
    Form(Form),
    Picker(Picker),
    /// A menu of commands at `at`, in the points of `window`, the window
    /// it was asked from: it opens there ([`Request::menu`]).
    Menu {
        at: egui::Pos2,
        items: Vec<MenuItem>,
        window: egui::ViewportId,
    },
    Notify(Level, helios_core::Message),
    /// A command to run as whom (a paste whose edit is the shell's: the
    /// workspace's network, the image's masks).
    Run(String, serde_json::Value, helios_shell::commands::Origin),
}

impl Request {
    /// A menu at `at` in the window `ctx` draws now (the window the
    /// click came from, a detached panel's or a focus window's): the
    /// shell opens it in that window, never in another one.
    pub fn menu(ctx: &egui::Context, at: egui::Pos2, items: Vec<MenuItem>) -> Self {
        Request::Menu {
            at,
            items,
            window: ctx.viewport_id(),
        }
    }
}

fn requests_id() -> Id {
    Id::unique("helios.requests")
}

/// Asks the shell for a dialog, a menu or a notice from inside a panel;
/// the shell shows it at the next frame. The request keeps the window
/// drawing now, where it was asked: a command it runs runs in that
/// window's origin ([`crate::command_origin`]), not in the main window's
/// pass that answers it. Windows embedded in the main one all draw in
/// its viewport, which then tells them apart from none: the window the
/// user worked in last stands for it.
pub fn request(ctx: &egui::Context, r: Request) {
    let window = (!ctx.embed_viewports()).then(|| ctx.viewport_id());
    push(ctx, r, window);
}

/// [`request`] asked from the window drawn in `window` (a test, or a
/// window asking outside its pass).
pub fn request_from(ctx: &egui::Context, window: egui::ViewportId, r: Request) {
    push(ctx, r, Some(window));
}

fn push(ctx: &egui::Context, r: Request, window: Option<egui::ViewportId>) {
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Vec<(Request, Option<egui::ViewportId>)>>(requests_id())
            .push((r, window));
    });
}

/// Opens a context menu of commands on a widget's secondary click.
pub fn context_menu(response: &egui::Response, items: Vec<MenuItem>) {
    if response.secondary_clicked() {
        let at = response
            .interact_pointer_pos()
            .unwrap_or(response.rect.left_bottom());
        request(&response.ctx, Request::menu(&response.ctx, at, items));
    }
}

/// What the windows asked, each with the window it was asked from
/// (`None`: a window embedded in the main one, not told apart).
pub(crate) fn take_requests(ctx: &egui::Context) -> Vec<(Request, Option<egui::ViewportId>)> {
    ctx.data_mut(|d| {
        std::mem::take(
            d.get_temp_mut_or_default::<Vec<(Request, Option<egui::ViewportId>)>>(requests_id()),
        )
    })
}

/// How an agent answers (`dialog.answer`).
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Primary,
    Cancel,
    /// A form's values (by field key).
    Values(Json),
    /// A picker's choice, by its value.
    Choice(String),
}

/// A value of Helios's as egui-pop's.
pub(crate) fn value(v: &Value) -> pop::Value {
    match v {
        Value::Float(x) => pop::Value::Float(*x),
        Value::Int(x) => pop::Value::Int(*x),
        Value::Bool(x) => pop::Value::Bool(*x),
        Value::Choice(x) => pop::Value::Choice(x.clone()),
        Value::List(x) => pop::Value::Floats(x.clone()),
        Value::Ints(x) => pop::Value::Ints(x.clone()),
        Value::Text(x) => pop::Value::Text(x.clone()),
    }
}

/// A descriptor of Helios's as egui-pop's: the same fields (egui-pop's
/// value store was extracted from Helios's).
pub(crate) fn descriptor(d: &Descriptor) -> pop::Descriptor {
    let mut out = pop::Descriptor::text(&d.label, "");
    out.ty = match d.ty {
        Type::Float => pop::Type::Float,
        Type::Int => pop::Type::Int,
        Type::Bool => pop::Type::Bool,
        Type::Choice => pop::Type::Choice,
        Type::Floats => pop::Type::Floats,
        Type::Ints => pop::Type::Ints,
        Type::Text => pop::Type::Text,
    };
    out.description.clone_from(&d.description);
    out.default = value(&d.default);
    out.hard = d.hard;
    out.soft = d.soft;
    out.step = d.step;
    out.coarse = d.coarse;
    out.unit.clone_from(&d.unit);
    out.display_scale = d.display_scale;
    out.precision = d.precision;
    out.choices.clone_from(&d.choices);
    out.count = d.count;
    out.capacity = d.capacity;
    out.path = d.path.as_ref().map(|p| {
        let kind = match p.kind {
            PathKind::Dir => pop::PathKind::Dir,
            PathKind::File => pop::PathKind::File,
        };
        let exts: Vec<&str> = p.extensions.iter().map(String::as_str).collect();
        let mut hint = pop::PathHint::new(kind, &exts);
        if let Some(title) = &p.title {
            hint = hint.title(title);
        }
        if let Some(purpose) = &p.purpose {
            hint = hint.purpose(purpose);
        }
        if let Some(name) = &p.filter_name {
            hint = hint.filter_name(name);
        }
        hint
    });
    out
}
