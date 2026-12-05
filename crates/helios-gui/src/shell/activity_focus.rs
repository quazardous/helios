//! The Activity: every background job in one place, a studio topology
//! laid out from its template ([`crate::panel_registry::ACTIVITY_TEMPLATE`]).
//!
//! - **The jobs list** (its navigator, on the start side) is egui-pop's
//!   Jobs panel, the one jobs list of the app: Helios declares the node's
//!   promises there as a row source ([`ROW_SOURCE`], `pop.jobs.rows`), a
//!   connected node's jobs grouped under that node. Each row has the
//!   kind's symbol, its state, its bar when the job says how far it is,
//!   its source and, held or failed, why, when it started and ended, and
//!   the key its repeated runs fold under; its actions run Helios's
//!   commands: Cancel (`activity.cancel`) and Retry or Resume
//!   (`activity.resume`), and Enter or a double click opens it
//!   (`activity.show`). egui-pop's filter bar filters by source and
//!   state. A click anywhere on a row selects its job.
//! - **Job detail** (its core, in the window's centre): the job opened's
//!   label, kind, source and who started it (the person, an agent, the
//!   command line, the node on its own); its start, elapsed time and
//!   time left; its progress and current step; the per-item outcome when
//!   it has items (an import's added, skipped and failed files, with the
//!   reasons); its log (the notes and states followed,
//!   [`crate::activity::LogLine`]); its console (the lines the job wrote,
//!   `helios.job.log`, heard in the journal); Cancel (unless the job says
//!   it cannot stop; a connected node's job is cancelled on that node,
//!   through its relay), Retry when the failure may be retried, the
//!   notice its failure raised, and once done its result links: "Open
//!   folder" (an export, a backup, a snapshot), "Show in Library" (an
//!   import's photos, its session in the Library; a job naming its
//!   photos, a batch's or the trash's, exactly those: `library.show`) and
//!   "Import history" (the import window, whose History lists the
//!   record).
//!
//! The two panels know the bus, not each other: the list's selection is
//! its current item (egui-pop's `JobsService::selected`, said on the
//! journal as `jobs.selected`), and the detail follows it as the job in
//! view; `activity.show` selects a job in the list the same way. Both read the node's promises (`promises.list`, followed
//! by [`crate::activity::Activity`]), so a job an agent or the command
//! line started shows the same way as one started here. The status bar's
//! indicator opens the Activity on the job clicked (`activity.show` with
//! `id`); View › Activity and its key open it too.
//!
//! The Activity's home window (`activity`) is a centre-dock window
//! ([`super::focus_window`]): its panels are its content. Each opening
//! lays out the template's panels not shown anywhere yet, once; the user
//! then moves, closes and docks them as anywhere else. The window's pass
//! only queues what was asked ([`Event`]); the main window's pass runs
//! it.

use std::cell::RefCell;
use std::rc::Rc;

use egui::Context as Egui;
use egui_pop::api::AppHandle;
use egui_pop::api::bus::JobRowsAsk;
use egui_pop::api::windows::WindowId;
use egui_pop::core::icon::{IconWidget, Source};
use egui_pop::core::ui::{Space, TextRole, Tone, UiPop as _};
use egui_pop::model::job_rows::{JobRow, RowAction, RowActionKind, RowState};
use egui_pop::model::jobs::JobBadge;
use egui_pop::model::notice::Kept;
use helios_core::Message;
use helios_ui::{Progress, Scroll};
use helios_vault::promises::{Promise, State};
use serde_json::{Value, json};

use super::Shell;
use super::focus_window::{FocusWindow, WindowFocus};
use crate::activity::Ask as Action;
use crate::activity::{LogLine, Logged, paused_message};

/// The focus's OS window: its id, under which egui-pop keeps its size.
pub const WINDOW: &str = "activity";

/// The focus's window (`focus_window`).
pub(super) static FRAME: FocusWindow = FocusWindow {
    window: WINDOW,
    embedded: "helios.activity.embedded",
    min_size: egui::vec2(640.0, 360.0),
    max_default_size: egui::vec2(1100.0, 720.0),
    share: 0.8,
    centre_dock: true,
};

/// The row source the node's promises are in the jobs list
/// (`pop.jobs.rows`).
pub const ROW_SOURCE: &str = "helios.promises";
/// Who declares it, and asks the Activity's panels open.
const OWNER: &str = "helios.activity";
/// How many failed items the detail lists.
const FAILED_SHOWN: usize = 20;
/// How many lines of its console a job keeps.
const CONSOLE_LINES: usize = 500;
/// How many jobs' consoles are kept (the oldest forgotten).
const CONSOLES: usize = 100;

/// What the window asked of the shell, run at the main window's pass.
#[derive(Clone, Debug, PartialEq)]
enum Event {
    Ask(Action, String),
    /// A result link: a command with its arguments (the folder opened, the
    /// import window shown), or [`SHOW_IMPORT`]: the main window to the
    /// front, its Library on the import's photos.
    Link(String, Value),
}

/// The pseudo-command of "Show in Library" on an import: its session
/// shown in the Library (`id`: the import history's record), the main
/// window brought forward.
const SHOW_IMPORT: &str = "activity.showImport";

/// The pseudo-command of "Show in Library" on a job naming its photos
/// (`ids`): exactly those shown in the Library ([`crate::library::SHOW_COMMAND`]),
/// the main window brought forward.
const SHOW_PHOTOS: &str = "activity.showPhotos";

/// The pseudo-command of "Open in Notices" on a failed job's notice: the
/// Notices panel shown, the main window brought forward.
const OPEN_NOTICES: &str = "activity.openNotices";

/// A finished job's result links: what it says it made (its label, or
/// the words the job said it in; the command it runs and its arguments).
fn links(p: &Promise) -> Vec<(Message, Option<String>, String, Value)> {
    let State::Done { result } = &p.state else {
        return Vec::new();
    };
    let mut links = Vec::new();
    if let Some(history) = result["history"].as_str() {
        links.push((
            Message::new("gui-jobs-show-library", "Show in Library"),
            None,
            SHOW_IMPORT.to_string(),
            json!({ "id": history, "select": true }),
        ));
        links.push((
            Message::new("gui-jobs-import-record", "Import history"),
            None,
            super::import_window::COMMAND.to_string(),
            json!({}),
        ));
    }
    // The photos the job named (a batch's, the trash's): exactly those
    // in the Library.
    if result["history"].is_null()
        && let Some(images) = result["images"].as_array().filter(|i| !i.is_empty())
    {
        links.push((
            Message::new("gui-jobs-show-library", "Show in Library"),
            None,
            SHOW_PHOTOS.to_string(),
            json!({ "ids": images }),
        ));
    }
    if let Some(folder) = result["folder"].as_str() {
        links.push((
            Message::new("gui-jobs-open-folder", "Open folder"),
            None,
            super::export::OPEN_FOLDER.to_string(),
            json!({ "path": folder }),
        ));
    }
    // What the job finished offering (a batch's "Open folder"), in the
    // words it said them.
    for a in result["actions"].as_array().into_iter().flatten() {
        if let (Some(title), Some(command)) = (a["title"].as_str(), a["command"].as_str()) {
            links.push((
                Message::new("gui-jobs-open-folder", "Open folder"),
                Some(title.to_string()),
                command.to_string(),
                a["args"].clone(),
            ));
        }
    }
    links
}

/// Whether a job may be cancelled: its request says when it may not (a
/// snapshot, a job of another node, work with no end).
fn cancellable(p: &Promise) -> bool {
    !p.state.is_settled()
        && !p.cancel_asked
        && (p.request["cancellable"].as_bool() != Some(false) || relayed(p).is_some())
}

/// Whether a person may pause `p`'s work (its request says `pausable`:
/// the image map's): running, not paused yet.
fn pausable(p: &Promise) -> bool {
    !p.state.is_settled()
        && p.paused.is_none()
        && p.request[helios_node_core::job_promises::PAUSABLE].as_bool() == Some(true)
}

/// The job of a connected node a promise mirrors, when it can be
/// cancelled there (`relayed`): its id, `node:<name>/<id>`.
fn relayed(p: &Promise) -> Option<&str> {
    p.request[helios_node_core::job_promises::RELAYED]
        .as_bool()
        .filter(|r| *r)
        .and(p.request[helios_node_core::job_promises::JOB].as_str())
}

/// The journal ids of the job a promise stands for: its owner (the job
/// its work reports under) and, for a mirrored job, the job it mirrors.
fn job_of(p: &Promise) -> Vec<&str> {
    let mut ids = vec![p.owner.as_str()];
    if let Some(job) = p.request[helios_node_core::job_promises::JOB].as_str() {
        ids.push(job);
    }
    ids
}

/// The notice a job's failure raised (`crate::notices::job_failed`), the
/// newest, among the notices kept.
fn job_notice(app: &egui_pop::api::AppHandle, p: &Promise) -> Option<Kept> {
    let subjects: Vec<String> = job_of(p)
        .into_iter()
        .map(crate::notices::job_subject)
        .collect();
    app.notices().into_iter().rev().find(|k| {
        k.notice
            .subject
            .as_ref()
            .is_some_and(|s| subjects.contains(s))
    })
}

/// The focus's state, shared by the shell and the window's content.
#[derive(Default)]
pub(crate) struct Jobs {
    open: bool,
    /// The OS window opened for it, not seen closed since.
    shown: Option<WindowId>,
    /// The promises as last read, newest first.
    promises: Vec<Promise>,
    /// The selected job's log.
    log: Vec<LogLine>,
    /// The notice the selected job's failure raised, if any.
    notice: Option<egui_pop::model::notice::Notice>,
    /// Each job's console, by job id: the lines it wrote (`helios.job.log`),
    /// heard in the journal since the shell started.
    consoles: std::collections::BTreeMap<String, Vec<String>>,
    /// The jobs in the order their console started, oldest first.
    console_order: std::collections::VecDeque<String>,
    /// The journal read so far.
    console_seen: egui_pop::api::host::Seq,
    /// The job the detail shows.
    selected: Option<String>,
    /// The rows the jobs list was last given ([`ROW_SOURCE`]).
    said: Option<Vec<JobRow>>,
    /// The jobs list's selection as last read (egui-pop's
    /// `JobsService::selected`): the detail follows a row of
    /// [`ROW_SOURCE`] selected there.
    listed: Option<egui_pop::api::jobs::JobRef>,
    /// The job the detail showed when the list last heard of it.
    told: Option<String>,
    /// The template laid out since the window opened.
    laid: bool,
    /// The result links run, oldest first (for tests and agents).
    linked: Vec<(String, Value)>,
    /// Now, in seconds since the epoch.
    now: u64,
    /// The clock, frozen (pictures of the focus).
    frozen: Option<u64>,
    events: Vec<Event>,
}

/// The focus: its state shared with the window's content.
#[derive(Default)]
pub(super) struct ActivityFocus {
    pub(super) state: Rc<RefCell<Jobs>>,
}

/// The time zone the focus shows its times in: the machine's, or UTC
/// while its clock is frozen for pictures, so a picture comes out the same
/// on every machine whatever its zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Zone {
    Local,
    Utc,
}

impl Zone {
    /// Instant `at` (seconds since the epoch) in this zone, as `pattern`
    /// (`chrono` format); empty when out of range.
    fn format(self, at: u64, pattern: &str) -> String {
        match self {
            Self::Local => in_zone(at, &chrono::Local, pattern),
            Self::Utc => in_zone(at, &chrono::Utc, pattern),
        }
    }
}

fn in_zone<Tz>(at: u64, zone: &Tz, pattern: &str) -> String
where
    Tz: chrono::TimeZone,
    Tz::Offset: std::fmt::Display,
{
    chrono::DateTime::from_timestamp(at.cast_signed(), 0)
        .map(|t| t.with_timezone(zone).format(pattern).to_string())
        .unwrap_or_default()
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn text(ui: &egui::Ui, m: Message) -> String {
    crate::i18n::text(ui.ctx(), m)
}

/// A duration in seconds, short: "42 s", "3 min 05 s", "1 h 02 min".
fn span(seconds: u64) -> String {
    match seconds {
        s if s < 60 => format!("{s} s"),
        s if s < 3600 => format!("{} min {:02} s", s / 60, s % 60),
        s => format!("{} h {:02} min", s / 3600, (s % 3600) / 60),
    }
}

/// The icon of a kind of job.
fn kind_icon(kind: &str) -> &'static str {
    match kind {
        "import" => "phosphor:tray-arrow-down",
        "export" | "batch" => "phosphor:export",
        "trash" => "phosphor:trash",
        "backup" => "phosphor:hard-drives",
        "snapshot" => "phosphor:floppy-disk",
        "render" => "phosphor:image",
        "calibration" => "phosphor:crosshair",
        "health" => "phosphor:heartbeat",
        "map" => "phosphor:map-trifold",
        "thumbs" => "phosphor:images",
        "capture" | "cull" | "workshop-run" => "phosphor:sparkle",
        _ => "phosphor:pulse",
    }
}

/// How far `done` of `total` is, from 0 to 1, when the job says.
fn fraction(state: &State) -> Option<f32> {
    match state {
        State::Running {
            done,
            total: Some(total),
            ..
        } if *total > 0 => Some((*done as f64 / *total as f64).min(1.0) as f32),
        _ => None,
    }
}

/// Where a job reads from, when its request says.
fn source(p: &Promise) -> Option<String> {
    match &p.request["source"] {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Object(o) => o
            .get("label")
            .or_else(|| o.get("id"))
            .and_then(Value::as_str)
            .map(String::from),
        _ => None,
    }
}

/// Who started a job, from its request's `origin`.
fn started_by(p: &Promise) -> Message {
    match p.request["origin"].as_str() {
        Some("user") => Message::new("gui-jobs-by-user", "You"),
        Some("agent") => Message::new("gui-jobs-by-agent", "An agent"),
        Some("cli") => Message::new("gui-jobs-by-cli", "The command line"),
        _ => Message::new("gui-jobs-by-node", "Automatic"),
    }
}

/// A job's state, held or not.
fn promise_state_message(p: &Promise) -> Message {
    match &p.paused {
        Some(paused) if !p.state.is_settled() => paused_message(paused),
        _ => state_message(&p.state),
    }
}

fn state_message(s: &State) -> Message {
    match s {
        State::Pending => Message::new("gui-promise-pending", "Waiting to start"),
        State::Running { .. } => Message::new("gui-jobs-state-running", "Running"),
        State::Done { .. } => Message::new("gui-promise-done", "Done"),
        State::Failed { reason, .. } => Message::new("gui-promise-failed", "Failed: { $reason }")
            .with("reason", reason.as_str()),
        State::Cancelled => Message::new("gui-promise-cancelled", "Cancelled"),
    }
}

impl Jobs {
    /// The zone times are shown in: UTC while the clock is frozen.
    fn zone(&self) -> Zone {
        if self.frozen.is_some() {
            Zone::Utc
        } else {
            Zone::Local
        }
    }

    /// The jobs in the list's order: running first, then the rest,
    /// newest first.
    fn ordered(&self) -> Vec<&Promise> {
        let running = self.promises.iter().filter(|p| !p.state.is_settled());
        let settled = self.promises.iter().filter(|p| p.state.is_settled());
        running.chain(settled).collect()
    }

    /// The job the detail shows: the one opened, the first one's when
    /// none is or it is gone.
    fn fix_selection(&mut self) {
        let kept = self
            .selected
            .as_ref()
            .is_some_and(|s| self.promises.iter().any(|p| &p.id == s));
        if !kept {
            self.selected = self.ordered().first().map(|p| p.id.clone());
        }
    }

    /// The jobs list's selection, followed: a row of [`ROW_SOURCE`]
    /// selected there (a click, the arrows) is the job the detail shows.
    fn follow_list(&mut self, app: &AppHandle) {
        let Some(jobs) = app.service(&egui_pop::api::jobs::JOBS) else {
            return;
        };
        let listed = jobs.selected();
        if listed == self.listed {
            return;
        }
        self.listed.clone_from(&listed);
        if let Some(at) = listed.filter(|at| at.source == ROW_SOURCE) {
            self.selected = Some(at.id);
            self.told.clone_from(&self.selected);
        }
    }

    /// The job the detail shows, when the shell chose it (`activity.show`,
    /// the first one when none was), selected in the jobs list too.
    fn tell_list(&mut self, app: &AppHandle) {
        if self.selected == self.told {
            return;
        }
        let Some(jobs) = app.service(&egui_pop::api::jobs::JOBS) else {
            return;
        };
        self.told.clone_from(&self.selected);
        if let Some(id) = &self.selected {
            let at = egui_pop::api::jobs::JobRef::new(ROW_SOURCE, id.clone());
            jobs.select(Some(at.clone()));
            self.listed = Some(at);
        }
    }

    fn selected(&self) -> Option<&Promise> {
        let id = self.selected.as_ref()?;
        self.promises.iter().find(|p| &p.id == id)
    }

    /// The Job detail panel's content, scrolled; drawn in the Activity's
    /// own window, what it asked goes to the main window's pass.
    fn panel_ui(&mut self, ui: &mut egui::Ui, app: &AppHandle) {
        self.fix_selection();
        helios_ui::scroll(ui, "helios.activity.detail", Scroll::Region, |ui| {
            self.detail_ui(ui);
        });
        if !self.events.is_empty() && ui.ctx().viewport_id() != egui::ViewportId::ROOT {
            super::main_pass::ask(app, WINDOW);
        }
    }

    /// The jobs list's rows of the node's promises, in its order: what
    /// each says (its state, bar, source, why it is held or failed), the
    /// kind's symbol, the node a relayed job runs on as its group, and
    /// its actions.
    fn job_rows(&self, ctx: &Egui) -> Vec<JobRow> {
        let tr = |m: Message| crate::i18n::text(ctx, m);
        self.ordered()
            .into_iter()
            .map(|p| {
                let state = match &p.state {
                    _ if (p.paused.is_some() || p.cancel_asked) && !p.state.is_settled() => {
                        RowState::Waiting
                    }
                    State::Pending => RowState::Queued,
                    State::Running { .. } => RowState::Running,
                    State::Done { .. } | State::Cancelled => RowState::Done,
                    State::Failed { .. } => RowState::Failed,
                };
                let mut row = JobRow::new(p.id.clone(), p.label.clone(), state)
                    .badge(JobBadge::new(kind_icon(&p.kind), &p.kind));
                if let Some(f) = fraction(&p.state) {
                    row = row.progress(f64::from(f));
                }
                let mut detail: Vec<String> = source(p).into_iter().collect();
                match (&p.state, &p.paused) {
                    (s, Some(paused)) if !s.is_settled() => detail.push(tr(paused_message(paused))),
                    (State::Running { done, total, .. }, _) => detail.push(tr(match total {
                        Some(total) => {
                            Message::new("gui-promise-counts", "{ $done } of { $total }")
                                .with("done", *done)
                                .with("total", *total)
                        }
                        None => Message::new("gui-promise-so-far", "{ $done } so far")
                            .with("done", *done),
                    })),
                    (s @ (State::Failed { .. } | State::Cancelled), _) => {
                        detail.push(tr(state_message(s)));
                    }
                    _ => {}
                }
                if p.cancel_asked && !p.state.is_settled() {
                    detail.push(tr(Message::new("gui-promise-cancelling", "Cancelling…")));
                }
                if !detail.is_empty() {
                    row = row.detail(detail.join(" · "));
                }
                if let Some(node) = relayed(p).and_then(|job| crate::relay::split_node_job(job)) {
                    row = row.group(tr(
                        Message::new("gui-jobs-on-node", "On { $node }").with("node", node.0)
                    ));
                }
                // When it started and ended, and what its repeated runs
                // fold under: the same kind of work on the same thing.
                row = row
                    .started(p.created as f64)
                    .fold(format!("{}:{}", p.kind, p.label));
                if p.state.is_settled() {
                    row = row.ended(p.updated as f64);
                }
                let id = json!({ "id": p.id });
                // Enter or a double click on the row: no button, the
                // selection already shows it in the detail.
                row = row.action(
                    RowAction::new(RowActionKind::Open, crate::activity::COMMAND).args(id.clone()),
                );
                if cancellable(p) {
                    row = row.action(
                        RowAction::new(RowActionKind::Cancel, crate::activity::CANCEL)
                            .args(id.clone()),
                    );
                }
                if p.paused.is_some() && !p.state.is_settled() {
                    row = row.action(
                        RowAction::new(RowActionKind::Retry, crate::activity::RESUME)
                            .args(id.clone())
                            .title(tr(Message::new("gui-promise-resume", "Resume"))),
                    );
                } else if matches!(
                    p.state,
                    State::Failed {
                        retryable: true,
                        ..
                    }
                ) {
                    row = row.action(
                        RowAction::new(RowActionKind::Retry, crate::activity::RESUME).args(id),
                    );
                }
                row
            })
            .collect()
    }

    /// Folds the journal's `helios.job.log` lines since the last call into the
    /// jobs' consoles.
    fn hear_consoles(&mut self, app: &egui_pop::api::AppHandle) {
        for e in app.events_since(self.console_seen) {
            self.console_seen = e.seq;
            if e.name != helios_core::jobs::LOG {
                continue;
            }
            let (Some(id), Some(line)) = (e.data["id"].as_str(), e.data["text"].as_str()) else {
                continue;
            };
            self.console_line(id, line);
        }
    }

    /// Adds `line` to job `id`'s console.
    fn console_line(&mut self, id: &str, line: &str) {
        if !self.consoles.contains_key(id) {
            self.console_order.push_back(id.to_string());
            while self.console_order.len() > CONSOLES {
                if let Some(old) = self.console_order.pop_front() {
                    self.consoles.remove(&old);
                }
            }
        }
        let lines = self.consoles.entry(id.to_string()).or_default();
        lines.push(line.to_string());
        if lines.len() > CONSOLE_LINES {
            lines.remove(0);
        }
    }

    /// The console of the job promise `p` mirrors (`job` in its request).
    fn console(&self, p: &Promise) -> &[String] {
        p.request[helios_node_core::job_promises::JOB]
            .as_str()
            .and_then(|job| self.consoles.get(job))
            .map_or(&[], Vec::as_slice)
    }

    /// The Job detail panel, for the job selected.
    #[allow(
        clippy::too_many_lines,
        reason = "the detail's sections in their order"
    )]
    fn detail_ui(&mut self, ui: &mut egui::Ui) {
        // Its tab says what it is: no title of its own.
        let Some(p) = self.selected().cloned() else {
            ui.muted(text(
                ui,
                Message::new("gui-jobs-none-selected", "No job selected"),
            ));
            return;
        };
        ui.horizontal(|ui| {
            ui.add(IconWidget::new(Source::named(
                kind_icon(&p.kind),
                "activity detail",
            )));
            ui.section_title(&p.label);
        });
        let mut fields: Vec<(String, String)> = Vec::new();
        let mut field = |name: Message, value: String| fields.push((text(ui, name), value));
        field(Message::new("gui-jobs-kind", "Kind"), p.kind.clone());
        if let Some(s) = source(&p) {
            field(Message::new("gui-jobs-source", "Source"), s);
        }
        let by = text(ui, started_by(&p));
        field(Message::new("gui-jobs-started-by", "Started by"), by);
        let state = text(ui, promise_state_message(&p));
        field(Message::new("gui-jobs-state", "State"), state);
        if let Some(until) = p.paused.as_ref().and_then(|w| w.until)
            && !p.state.is_settled()
        {
            let at = self.zone().format(until, "%H:%M:%S");
            field(Message::new("gui-jobs-goes-on", "Goes on at"), at);
        }
        let start = self.zone().format(p.created, "%Y-%m-%d %H:%M:%S");
        field(Message::new("gui-jobs-started", "Started"), start);
        let end = if p.state.is_settled() {
            p.updated
        } else {
            self.now
        };
        let elapsed = end.saturating_sub(p.created);
        field(Message::new("gui-jobs-elapsed", "Elapsed"), span(elapsed));
        if let State::Running {
            done,
            total: Some(total),
            ..
        } = &p.state
            && *done > 0
            && total > done
        {
            let left = elapsed.saturating_mul(total - done) / done;
            field(Message::new("gui-jobs-left", "Time left"), span(left));
        }
        if p.attempts > 1 {
            field(
                Message::new("gui-jobs-attempts", "Attempts"),
                p.attempts.to_string(),
            );
        }
        helios_ui::details(ui, "helios.activity.fields", &fields);
        ui.space_role(Space::Group);
        match &p.state {
            State::Running { done, total, note } => {
                helios_ui::progress(ui, Progress::Block, &p.label, fraction(&p.state));
                let counts = match total {
                    Some(total) => Message::new("gui-promise-counts", "{ $done } of { $total }")
                        .with("done", *done)
                        .with("total", *total),
                    None => {
                        Message::new("gui-promise-so-far", "{ $done } so far").with("done", *done)
                    }
                };
                ui.text_role(TextRole::Body, text(ui, counts));
                if let Some(note) = note {
                    ui.horizontal(|ui| {
                        ui.text_role(
                            TextRole::Body,
                            text(ui, Message::new("gui-jobs-step", "Now")),
                        );
                        ui.muted(note);
                    });
                }
            }
            State::Done { result } => outcome_ui(ui, result),
            // The state's line above says the rest.
            _ => {}
        }
        ui.space_role(Space::Group);
        ui.horizontal(|ui| {
            let secondary = helios_ui::Action::Secondary;
            if p.paused.is_some() && !p.state.is_settled() {
                let resume = text(ui, Message::new("gui-promise-resume", "Resume"));
                if helios_ui::action(ui, helios_ui::Action::Primary, &resume).clicked() {
                    self.events.push(Event::Ask(Action::Retry, p.id.clone()));
                }
            } else if pausable(&p) {
                let pause = text(ui, Message::new("gui-promise-pause", "Pause"));
                if helios_ui::action(ui, secondary, &pause).clicked() {
                    self.events.push(Event::Ask(Action::Pause, p.id.clone()));
                }
            }
            if cancellable(&p) {
                let cancel = text(ui, Message::new("gui-promise-cancel", "Cancel"));
                if helios_ui::action(ui, secondary, &cancel).clicked() {
                    self.events.push(Event::Ask(Action::Cancel, p.id.clone()));
                }
            }
            if matches!(
                p.state,
                State::Failed {
                    retryable: true,
                    ..
                }
            ) {
                let retry = text(ui, Message::new("gui-promise-retry", "Retry"));
                if helios_ui::action(ui, secondary, &retry).clicked() {
                    self.events.push(Event::Ask(Action::Retry, p.id.clone()));
                }
            }
            for (label, said, command, args) in links(&p) {
                let label = said.unwrap_or_else(|| text(ui, label));
                if helios_ui::action(ui, secondary, &label).clicked() {
                    self.events.push(Event::Link(command, args));
                }
            }
        });
        // The notice its failure raised: what it says, its details to
        // copy, and the way to the Notices panel.
        if let Some(mut notice) = self.notice.clone() {
            // Its own "Show in Activity" leads here.
            notice.actions.clear();
            ui.space_role(Space::Group);
            let open = text(ui, Message::new("gui-jobs-open-notices", "Open in Notices"));
            let mut clicked = false;
            egui_pop::core::note::Note::from_notice(&notice)
                .announced(false)
                .id_salt("helios.activity.notice")
                .show_with(ui, |ui| {
                    clicked = helios_ui::action(ui, helios_ui::Action::Secondary, &open).clicked();
                });
            if clicked {
                self.events
                    .push(Event::Link(OPEN_NOTICES.to_string(), Value::Null));
            }
        }
        ui.space_role(Space::Group);
        ui.text_role(
            TextRole::Body,
            text(ui, Message::new("gui-jobs-log", "Log")),
        );
        ui.card(Tone::Neutral, |ui| {
            ui.set_min_width(ui.available_width());
            if self.log.is_empty() {
                ui.muted("—");
            }
            for line in &self.log {
                let at = self.zone().format(line.at, "%H:%M:%S");
                let said = match &line.what {
                    Logged::Note(n) => n.clone(),
                    Logged::State(name, reason) => match (*name, reason) {
                        ("failed", Some(r)) => text(
                            ui,
                            Message::new("gui-promise-failed", "Failed: { $reason }")
                                .with("reason", r.as_str()),
                        ),
                        ("pending", _) => {
                            text(ui, Message::new("gui-promise-pending", "Waiting to start"))
                        }
                        ("running", _) => {
                            text(ui, Message::new("gui-jobs-state-running", "Running"))
                        }
                        ("done", _) => text(ui, Message::new("gui-promise-done", "Done")),
                        ("cancelled", _) => {
                            text(ui, Message::new("gui-promise-cancelled", "Cancelled"))
                        }
                        (other, _) => other.to_string(),
                    },
                };
                ui.horizontal(|ui| {
                    ui.meta(at);
                    ui.code_text(said);
                });
            }
        });
        // What the job wrote as it went (its `helios.job.log` lines): its
        // console, newest at the bottom.
        let console = self.console(&p);
        if !console.is_empty() {
            ui.space_role(Space::Group);
            ui.text_role(
                TextRole::Body,
                text(ui, Message::new("gui-jobs-console", "Console")),
            );
            ui.card(Tone::Neutral, |ui| {
                ui.set_min_width(ui.available_width());
                helios_ui::scroll(ui, "helios.activity.console", Scroll::Tail, |ui| {
                    for line in console {
                        ui.code_text(line);
                    }
                });
            });
        }
    }
}

/// A finished job's per-item outcome: an import's counts and the files
/// that failed with their reasons.
fn outcome_ui(ui: &mut egui::Ui, result: &Value) {
    let report = &result["report"];
    let mut counts: Vec<(String, String)> = Vec::new();
    if report.is_object() {
        let count = |k: &str| report[k].as_u64().unwrap_or(0);
        for (key, m) in [
            ("added", Message::new("gui-jobs-added", "Added")),
            ("skipped", Message::new("gui-jobs-skipped", "Skipped")),
            (
                "unchanged",
                Message::new("gui-jobs-unchanged", "Already there"),
            ),
            ("failed", Message::new("gui-jobs-items-failed", "Failed")),
        ] {
            if key == "added" || count(key) > 0 {
                counts.push((text(ui, m), count(key).to_string()));
            }
        }
    } else if let Some(done) = result["done"].as_u64() {
        // A job of the desktop's, mirrored: how many it did, skipped and
        // failed.
        counts.push((
            text(ui, Message::new("gui-jobs-items-done", "Done")),
            match result["total"].as_u64() {
                Some(total) => format!("{done}/{total}"),
                None => done.to_string(),
            },
        ));
        let skipped = result["skipped"].as_u64().unwrap_or(0);
        if skipped > 0 {
            counts.push((
                text(ui, Message::new("gui-jobs-skipped", "Skipped")),
                skipped.to_string(),
            ));
        }
        let failed = result["failed"].as_array().map_or(0, Vec::len);
        if failed > 0 {
            counts.push((
                text(ui, Message::new("gui-jobs-items-failed", "Failed")),
                failed.to_string(),
            ));
        }
    } else {
        ui.text_role(
            TextRole::Body,
            text(ui, Message::new("gui-promise-done", "Done")),
        );
    }
    if !counts.is_empty() {
        helios_ui::details(ui, "helios.activity.outcome", &counts);
    }
    if let Some(folder) = result["folder"].as_str() {
        ui.horizontal(|ui| {
            ui.text_role(
                TextRole::Body,
                text(ui, Message::new("gui-jobs-folder", "Folder")),
            );
            ui.muted(folder);
        });
    }
    let failed = result["failed"].as_array().map_or(&[][..], Vec::as_slice);
    for f in failed.iter().take(FAILED_SHOWN) {
        let path = f["path"].as_str().unwrap_or_default();
        let name = std::path::Path::new(path)
            .file_name()
            .map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
        ui.horizontal(|ui| {
            ui.text_role(TextRole::Body, name);
            ui.text_tone(Tone::Danger, f["error"].as_str().unwrap_or_default());
        });
    }
}

/// The window's title.
fn window_title() -> Message {
    Message::new("gui-jobs-window", "Activity")
}

impl WindowFocus for Jobs {
    fn is_open(&self) -> bool {
        self.open
    }

    fn set_open(&mut self, open: bool) {
        self.open = open;
    }

    fn shown(&mut self) -> &mut Option<WindowId> {
        &mut self.shown
    }

    fn title(&self, ctx: &Egui) -> String {
        crate::i18n::text(ctx, window_title())
    }

    fn window_ui(&mut self, _ui: &mut egui::Ui) {
        // A centre-dock window: its panels are its content.
    }

    fn asks_main_pass(&self) -> bool {
        !self.events.is_empty()
    }
}

impl Shell {
    /// `activity.show`: opens the Activity focus, job `id` selected when
    /// given (a promise of `promises.list`), or the promise mirroring job
    /// `job` (its journal id, as a failed job's notice names it). Open
    /// already, its window comes forward.
    pub(super) fn open_activity(&mut self, args: &Value) {
        self.core.activity.acknowledge();
        super::focus_window::open(self.core.app.handle(), &self.activity_focus.state);
        let mirrored = args["job"].as_str().and_then(|job| {
            self.core
                .activity
                .promises()
                .into_iter()
                .find(|p| job_of(p).contains(&job))
                .map(|p| p.id)
        });
        let mut j = self.activity_focus.state.borrow_mut();
        if let Some(id) = args["id"].as_str().or(mirrored.as_deref()) {
            j.selected = Some(id.to_string());
        }
        // The template's panels closed since open again: the job asked
        // for shows in its detail.
        j.laid = false;
    }

    /// `activity.resume`: held promise `id` goes on now (`promises.retry`
    /// on the node).
    pub(super) fn resume_activity(&mut self, args: &Value) -> Result<Value, String> {
        let id = args["id"]
            .as_str()
            .ok_or("`id`: the held promise to resume")?;
        if !self.core.activity.has_node() {
            return Err("no library open: its tasks run on its node".into());
        }
        self.core.activity.ask(Action::Retry, id);
        Ok(Value::Null)
    }

    /// `activity.pause`: running promise `id`, whose work can pause (the
    /// image map's), paused (`promises.pause` on the node);
    /// `activity.resume` lets it go on.
    pub(super) fn pause_activity(&mut self, args: &Value) -> Result<Value, String> {
        let id = args["id"]
            .as_str()
            .ok_or("`id`: the running promise to pause")?;
        if !self.core.activity.has_node() {
            return Err("no library open: its tasks run on its node".into());
        }
        self.core.activity.ask(Action::Pause, id);
        Ok(json!({ "pausing": id }))
    }

    /// `activity.cancel`: running promise `id` cancelled. A job relayed
    /// from a connected node is cancelled there, through its relay; a job
    /// running in this process is stopped here, the way it gave when it
    /// started; else the node is asked (`promises.cancel`).
    pub(super) fn cancel_activity(&mut self, args: &Value) -> Result<Value, String> {
        let id = args["id"]
            .as_str()
            .ok_or("`id`: the running promise to cancel")?;
        let promise = self
            .core
            .activity
            .promises()
            .into_iter()
            .find(|p| p.id == id)
            .ok_or_else(|| format!("no task `{id}`"))?;
        if promise.state.is_settled() {
            return Err(format!("task `{id}` has ended"));
        }
        if let Some(job) = relayed(&promise) {
            let (node, own) = crate::relay::split_node_job(job)
                .ok_or_else(|| format!("`{job}` is not a node's job"))?;
            return self
                .core
                .relays
                .borrow()
                .get(node)
                .ok_or_else(|| format!("node `{node}` is not followed any more"))?
                .cancel(own);
        }
        let job = promise.request[helios_node_core::job_promises::JOB]
            .as_str()
            .unwrap_or(&promise.owner);
        if self.core.jobs.cancel(job).is_ok() {
            return Ok(json!({ "cancelling": id }));
        }
        if !self.core.activity.has_node() {
            return Err("no library open: its tasks run on its node".into());
        }
        self.core.activity.ask(Action::Cancel, id);
        Ok(json!({ "cancelling": id }))
    }

    /// Cancel or Retry asked on promise `id`: of the node's promises; a job
    /// relayed from a connected node is cancelled there, through its relay
    /// (`job.cancel` to its control endpoint).
    fn ask_activity(&mut self, action: Action, id: &str) {
        let relayed = {
            let j = self.activity_focus.state.borrow();
            j.promises
                .iter()
                .find(|p| p.id == id)
                .and_then(relayed)
                .map(String::from)
        };
        match (action, relayed) {
            (Action::Cancel, Some(job)) => {
                let cancelled = crate::relay::split_node_job(&job)
                    .ok_or_else(|| format!("`{job}` is not a node's job"))
                    .and_then(|(node, own)| {
                        self.core
                            .relays
                            .borrow()
                            .get(node)
                            .ok_or_else(|| format!("node `{node}` is not followed any more"))?
                            .cancel(own)
                    });
                if let Err(e) = cancelled {
                    self.warn(format!("{job}: {e}"));
                }
            }
            _ => self.core.activity.ask(action, id),
        }
    }

    /// Runs a result link of the detail: the import's session shown in
    /// the Library, the main window brought forward; or the link's
    /// command.
    fn run_link(&mut self, command: &str, args: &Value) {
        let shown = match command {
            SHOW_IMPORT => Some(crate::library::IMPORT_SESSION_COMMAND),
            SHOW_PHOTOS => Some(crate::library::SHOW_COMMAND),
            _ => None,
        };
        if command == OPEN_NOTICES {
            let app = self.core.app.handle();
            let _ = app.focus_panel(&egui_pop::api::notices::PANEL_NOTICES);
            app.raise_window(&WindowId::main());
            self.activity_focus
                .state
                .borrow_mut()
                .linked
                .push((command.to_string(), args.clone()));
            return;
        }
        let ran = if let Some(shown) = shown {
            let ran = self.run(shown, args.clone(), helios_shell::commands::Origin::User);
            self.core.app.handle().raise_window(&WindowId::main());
            ran
        } else {
            self.run(command, args.clone(), helios_shell::commands::Origin::User)
        };
        if let Err(e) = ran {
            self.warn(format!("{command}: {e}"));
        }
        self.activity_focus
            .state
            .borrow_mut()
            .linked
            .push((command.to_string(), args.clone()));
    }

    /// Shows `promises` in the focus at a frozen time `now`, as if the
    /// node had answered them then: for pictures of the focus.
    pub fn show_activity_at(&mut self, promises: Vec<helios_vault::promises::Promise>, now: u64) {
        self.core.activity.show_promises(promises, now);
        self.activity_focus.state.borrow_mut().frozen = Some(now);
    }

    /// The Activity as it is, for tests and agents: open, the job its
    /// detail shows, the rows the jobs list was given in their order
    /// (each with whether it shows a bar), the result links and what ran.
    pub fn activity_focus_state(&self) -> Value {
        let j = self.activity_focus.state.borrow();
        let rows: Vec<Value> = j
            .said
            .iter()
            .flatten()
            .map(|r| json!({ "id": r.id, "bar": r.progress.is_some() }))
            .collect();
        let links: Vec<Value> = j
            .selected()
            .map(links)
            .unwrap_or_default()
            .into_iter()
            .map(|(_, _, command, args)| json!({ "command": command, "args": args }))
            .collect();
        let console = j
            .selected()
            .map(|p| j.console(p).to_vec())
            .unwrap_or_default();
        json!({ "open": j.open, "selected": j.selected, "rows": rows, "links": links,
                "console": console,
                "linked": j.linked.iter().map(|(c, a)| json!({ "command": c, "args": a }))
                    .collect::<Vec<_>>() })
    }

    /// Each frame of the main window: the promises read and given to the
    /// jobs list when they changed, what the Activity's panels asked run,
    /// its window opened or closed as the Activity is, and its template's
    /// panels laid out once it shows.
    pub(super) fn activity_frame(&mut self, ctx: &Egui) {
        let app = self.core.app.handle().clone();
        let (events, rows) = {
            let mut j = self.activity_focus.state.borrow_mut();
            j.hear_consoles(&app);
            j.promises = self.core.activity.promises();
            j.follow_list(&app);
            if j.open {
                j.now = j.frozen.unwrap_or_else(now);
                j.fix_selection();
                j.log = j
                    .selected
                    .as_ref()
                    .map(|id| self.core.activity.log(id))
                    .unwrap_or_default();
                let kept = j
                    .selected()
                    .filter(|p| matches!(p.state, State::Failed { .. }))
                    .and_then(|p| job_notice(&app, p));
                // Shown in the job's detail, the notice is read.
                if let Some(k) = kept.as_ref().filter(|k| !k.seen) {
                    app.see_notice(k.notice.id.clone());
                }
                j.notice = kept.map(|k| k.notice);
                if j.promises.iter().any(|p| !p.state.is_settled()) {
                    ctx.request_repaint_after(std::time::Duration::from_millis(500));
                }
            }
            j.tell_list(&app);
            let rows = j.job_rows(ctx);
            let rows = (j.said.as_ref() != Some(&rows)).then(|| {
                j.said = Some(rows.clone());
                rows
            });
            (std::mem::take(&mut j.events), rows)
        };
        if let Some(rows) = rows {
            let title =
                crate::i18n::text(ctx, Message::new("gui-jobs-row-source", "Library tasks"));
            app.request_job_rows(JobRowsAsk::new(ROW_SOURCE, title, OWNER, rows));
        }
        for event in events {
            match event {
                Event::Ask(action, id) => self.ask_activity(action, &id),
                Event::Link(command, args) => self.run_link(&command, &args),
            }
        }
        FRAME.follow(&app, ctx, &self.activity_focus.state);
        self.lay_activity(&app);
    }

    /// Once the Activity's window shows, after each opening: the
    /// template's panels laid out ([`FocusWindow::lay`]).
    fn lay_activity(&mut self, app: &AppHandle) {
        let (open, laid) = {
            let j = self.activity_focus.state.borrow();
            (j.open, j.laid)
        };
        let laid = FRAME.lay(
            app,
            &crate::panel_registry::ACTIVITY_TEMPLATE,
            OWNER,
            open,
            laid,
        );
        self.activity_focus.state.borrow_mut().laid = laid;
    }

    /// The Job detail panel's content: the job the Activity opened, from
    /// the shared state, wherever the panel is docked.
    pub(super) fn set_job_panel(&mut self) {
        let (state, app) = (
            self.activity_focus.state.clone(),
            self.core.app.handle().clone(),
        );
        self.set_content(crate::panel_registry::JOB_PANEL, move |ui| {
            if let Ok(mut j) = state.try_borrow_mut() {
                j.panel_ui(ui, &app);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_instant_reads_in_each_zone_and_a_frozen_clock_reads_in_utc() {
        // 2025-11-14 22:33:20 UTC.
        let at = 1_763_159_600;
        let paris = chrono::FixedOffset::east_opt(3600).unwrap();
        assert_eq!(in_zone(at, &chrono::Utc, "%H:%M:%S"), "22:33:20");
        assert_eq!(
            in_zone(at, &paris, "%Y-%m-%d %H:%M:%S"),
            "2025-11-14 23:33:20"
        );
        assert_eq!(Zone::Utc.format(at, "%H:%M:%S"), "22:33:20");
        let mut jobs = Jobs::default();
        assert_eq!(jobs.zone(), Zone::Local);
        jobs.frozen = Some(at);
        assert_eq!(jobs.zone(), Zone::Utc);
    }

    fn promise(id: &str, state: State) -> Promise {
        Promise {
            id: id.into(),
            owner: format!("job-{id}"),
            kind: "import".into(),
            label: id.into(),
            request: json!({ "origin": "agent" }),
            state,
            cancel_asked: false,
            attempts: 1,
            paused: None,
            created: 1,
            updated: 1,
        }
    }

    #[test]
    fn rows_put_running_jobs_first_with_their_actions() {
        let mut failed = promise(
            "p4",
            State::Failed {
                reason: "the disk is full".into(),
                retryable: true,
            },
        );
        failed.request = json!({ "origin": "agent", "source": "NAS" });
        let mut j = Jobs {
            promises: vec![
                failed,
                promise("p3", State::Done { result: json!({}) }),
                promise(
                    "p2",
                    State::Running {
                        done: 1,
                        total: Some(4),
                        note: None,
                    },
                ),
                promise("p1", State::Cancelled),
            ],
            ..Jobs::default()
        };
        let ctx = Egui::default();
        let rows = j.job_rows(&ctx);
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["p2", "p4", "p3", "p1"]);
        assert_eq!(rows[0].state, RowState::Running);
        assert_eq!(rows[0].progress, Some(0.25));
        assert_eq!(rows[0].detail.as_deref(), Some("1 of 4"));
        let kinds = |r: &JobRow| r.actions.iter().map(|a| a.kind).collect::<Vec<_>>();
        assert_eq!(
            kinds(&rows[0]),
            [RowActionKind::Open, RowActionKind::Cancel]
        );
        assert_eq!(rows[0].actions[0].command, crate::activity::COMMAND);
        assert_eq!(rows[0].actions[0].args, json!({ "id": "p2" }));
        assert_eq!(rows[1].state, RowState::Failed);
        assert_eq!(
            rows[1].detail.as_deref(),
            Some("NAS · Failed: the disk is full")
        );
        assert_eq!(kinds(&rows[1]), [RowActionKind::Open, RowActionKind::Retry]);
        assert_eq!(rows[3].state, RowState::Done);
        assert_eq!(kinds(&rows[3]), [RowActionKind::Open]);
        // The detail opens on the first row when none is asked.
        j.fix_selection();
        assert_eq!(j.selected.as_deref(), Some("p2"));
        assert_eq!(text_of(started_by(&j.promises[0])), "An agent");
    }

    fn text_of(m: Message) -> String {
        m.english
    }

    #[test]
    fn spans_read_short() {
        assert_eq!(span(42), "42 s");
        assert_eq!(span(185), "3 min 05 s");
        assert_eq!(span(3720), "1 h 02 min");
    }
}
