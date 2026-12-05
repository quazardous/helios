//! Helios's notices on egui-pop's model (`egui_pop::model::notice`): every
//! message the shell raises goes through [`AppHandle::report`], once, and
//! egui-pop's routing table picks where it shows (a toast, the status
//! bar's bell, the Notices panel). Background work never pops up: its
//! failures wait in the bell and the panel.
//!
//! What Helios adds to egui-pop's table ([`route`]):
//! - a user's plain information has no toast: it stays in the status bar
//!   and the history, as Helios always showed it; information offering
//!   an action ("Import photos…", "Show in Library") keeps its toast;
//! - a notice raised while a window draws its own toasts (the import
//!   window) is shown there by the shell, not again in the main window;
//! - a graphics device lost and not recovered ([`GPU_LOST`]) shows a
//!   toast: it changes what the user sees now.
//!
//! By origin:
//! - a job that failed ([`job_failed`]) is the user's when a person
//!   started it from this desktop (an export they asked for: a toast at
//!   once), its node's for a job a node's relay brought over, else
//!   background work (automatic, scheduled, an agent's): those two wait
//!   in the bell. Its notice carries the job ([`job_subject`]) and a
//!   button to it in the Activity focus, whose detail shows the job's
//!   notice back;
//! - a crash at the last start is the system's: a notice offering the
//!   report ([`crash_subject`]), no toast;
//! - a question (`Kind::Ask`) waits in the Decisions panel ([`asks`]).

use egui_pop::api::app::AppHandle;
use egui_pop::api::notices::{CommandError, NoticeRouting, Route, RouteCx, Surface, default_route};
use egui_pop::model::notice::{Notice, Origin, Severity};
use helios_core::Message;

use crate::dialogs::Level;

/// The place of a notice a window with its own toasts shows itself
/// ([`route`] gives it no toast in the main window).
pub const IN_WINDOW: &str = "helios/window";

/// Where a notice comes from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Source {
    /// The user's own action: they are looking.
    #[default]
    User,
    /// Background work: a job, an import, a watcher.
    Background,
    /// The system: the start, the graphics device, the library's files.
    System,
    /// A remote node, by its name.
    Node(String),
}

impl Source {
    /// The source of a fact heard on the bus: a remote node's, relayed
    /// (`relayed:<name>`), is that node's; any other is `otherwise`.
    pub fn of_fact(source: &str, otherwise: Source) -> Source {
        match source.strip_prefix("relayed:") {
            Some(node) if !node.is_empty() => Source::Node(node.to_string()),
            _ => otherwise,
        }
    }
}

/// A notice's severity for a shell's level.
pub fn severity(level: Level) -> Severity {
    match level {
        Level::Info => Severity::Info,
        Level::Warning => Severity::Warning,
        Level::Error => Severity::Error,
    }
}

/// `notice` from `source`: its origin, and a remote node's name.
pub fn from(notice: Notice, source: &Source) -> Notice {
    match source {
        Source::User => notice.origin(Origin::User),
        Source::Background => notice.origin(Origin::Background),
        Source::System => notice.origin(Origin::System),
        Source::Node(name) => notice.node(name.clone()),
    }
}

/// The technical chain of a failure, as its notice's details: the
/// command, then each cause, outermost first; the home folder written `~`
/// and no secret, as a bug report's (copyable, and kept in
/// `notices.json`).
pub fn details(report: &crate::report::Context) -> String {
    let mut lines = Vec::new();
    if let Some(c) = &report.command {
        lines.push(format!("command: {c}"));
    }
    if let Some(j) = &report.job {
        lines.push(format!("job: {j}"));
    }
    lines.extend(report.causes.iter().cloned());
    let system = crate::report::System::current();
    crate::report::redact(&lines.join("\n"), &system)
}

/// The hint of a command's failure told by its text alone.
pub fn command_hint() -> Message {
    Message::new(
        "gui-notice-command-hint",
        "Copy the details into a bug report if it keeps failing; the Log panel says what led to it.",
    )
}

/// A command's failure as egui-pop's [`CommandError`]. `told` is the
/// failure its handler told (`AppHandle::take_failure`): in the user's
/// words, it keeps its headline, reason, hint and details (redacted).
/// Otherwise the text `error` is technical, shown under "*Command* did
/// not work" with its details (redacted) and `hint` unless the handler
/// gave one.
pub fn command_error(told: Option<CommandError>, error: &str, hint: String) -> CommandError {
    let system = crate::report::System::current();
    let redact = |t: &str| crate::report::redact(t, &system);
    match told {
        Some(mut told) if told.user => {
            told.details = told.details.as_deref().map(redact);
            told
        }
        told => {
            let told = told.unwrap_or_default();
            let mut e = CommandError::technical(redact(error)).hint(told.hint.unwrap_or(hint));
            if let Some(r) = told.reason {
                e = e.reason(r);
            }
            if let Some(d) = told.details {
                e = e.details(redact(&d));
            }
            e
        }
    }
}

/// A new failure's id: what its "Bug report" action names
/// (`notice.details` with `{"failure": id}`), so an older notice opens
/// its own report, not the last one's.
pub fn next_failure() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// The arguments of a failure's "Bug report" action.
pub fn failure_args(failure: u64) -> serde_json::Value {
    serde_json::json!({ "failure": failure })
}

/// The notice a command's failure raises, from the user: `generic`
/// ("*Command* did not work") as its headline, its details, its hint,
/// its subject the command.
pub fn command_failed(id: &str, error: &CommandError, generic: String) -> Notice {
    error.to_notice(generic).subject(format!("command:{id}"))
}

/// "*Command* did not work", in the interface's language (egui-pop's
/// words, the command by its title).
pub fn command_failed_headline(app: &AppHandle, id: &str) -> String {
    let title = egui_pop::model::ids::CommandId::new(id)
        .ok()
        .and_then(|c| app.command(&c))
        .map_or_else(|| id.to_string(), |c| app.command_title(&c));
    egui_pop::core::strings::tr_args(
        &app.egui(),
        &egui_pop::api::strings::COMMAND_FAILED,
        &[("command", title.as_str())],
    )
}

/// Helios's routing: egui-pop's table ([`default_route`]), but a user's
/// plain information (offering no action) and a notice a window shows
/// itself ([`IN_WINDOW`]) get no toast in the main window.
pub fn route(notice: &Notice, cx: &RouteCx) -> Route {
    let mut route = default_route(notice, cx);
    let plain = notice.origin == Origin::User
        && notice.severity == Severity::Info
        && notice.actions.is_empty();
    let quiet = plain || notice.place.as_deref() == Some(IN_WINDOW);
    if quiet {
        route.surfaces.retain(|s| *s != Surface::Toast);
    } else if notice.origin == Origin::System
        && notice.severity == Severity::Error
        && notice.subject.as_deref() == Some(GPU_LOST)
    {
        route = route.toast();
    }
    route
}

/// What a job's notice is about: `job:<id>`, the id its journal gives it
/// (a node's `node:<name>/<id>`). The Activity focus finds a job's notice
/// by it.
pub fn job_subject(id: &str) -> String {
    format!("job:{id}")
}

/// A job's `origin` when a person started it from this desktop
/// (`helios_core::jobs::Start::origin`).
pub const BY_USER: &str = "user";

/// A job's `origin` for a command's: `user` for a person's, else the
/// caller's kind (`agent`, `script`, `midi`, `remote`).
pub fn job_origin(origin: &helios_shell::commands::Origin) -> &'static str {
    use helios_shell::commands::Origin;
    match origin {
        Origin::User => BY_USER,
        Origin::Agent(_) => "agent",
        Origin::Script(_) => "script",
        Origin::Midi => "midi",
        Origin::Remote(_) => "remote",
    }
}

/// Where a failed job comes from: a node's (`node:<name>/<id>`, the jobs
/// its relay brought over) is that node's; one a person started from this
/// desktop (`by_user`) is the user's, who waits on it; any other is
/// background work, which nobody waits on.
pub fn job_source(id: &str, by_user: bool) -> Source {
    match crate::relay::split_node_job(id) {
        Some((node, _)) if !node.is_empty() => Source::Node(node.to_string()),
        _ if by_user => Source::User,
        _ => Source::Background,
    }
}

/// A job that failed, as the journal said it (`helios.job.failed`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobFailure {
    /// Its id (a node's `node:<name>/<id>`).
    pub id: String,
    /// Its title, as its start gave it (else its id).
    pub title: String,
    /// Why, as the job said it.
    pub error: Option<String>,
    /// A person started it from this desktop (its start's `origin`).
    pub by_user: bool,
}

/// The notice of a failed job: `headline` ("Export of 3 photos failed"),
/// why as its reason, the job's id in its details (redacted), its subject
/// the job ([`job_subject`]), from [`job_source`] (the user's shows a
/// toast, background work's and a node's wait in the bell), and a button
/// showing it in the Activity focus (`show`, its label).
pub fn job_failed(failure: &JobFailure, headline: String, show: String) -> Notice {
    let system = crate::report::System::current();
    let mut details = format!("job: {}", failure.id);
    if let Some(e) = &failure.error {
        details.push('\n');
        details.push_str(e);
    }
    let notice = from(
        Notice::error(headline),
        &job_source(&failure.id, failure.by_user),
    )
    .details(crate::report::redact(&details, &system))
    .subject(job_subject(&failure.id))
    // Sent to the Activity, its Job detail selecting it ("Show in
    // Activity", `send.to`).
    .action_with(
        crate::send_to::COMMAND,
        show,
        crate::send_to::args(
            crate::panel_registry::ACTIVITY,
            crate::send_to::job(&failure.id),
        ),
    );
    match &failure.error {
        Some(e) => notice.reason(crate::report::redact(e, &system)),
        None => notice,
    }
}

/// The subject of the notice of a graphics device lost and not
/// recovered: the one system failure that shows a toast, as it changes
/// what the user sees now.
pub const GPU_LOST: &str = "engine:gpu-lost";

/// The subject of the notice offering a crash report of the last
/// session (`crash:<report's path>`).
pub fn crash_subject(path: &str) -> String {
    format!("crash:{path}")
}

/// [`route`] as a policy. Questions (`Kind::Ask`) go to the Decisions
/// surface by egui-pop's table; the Decisions panel lists those not
/// answered from the notices kept ([`asks`]).
#[derive(Clone, Copy, Debug, Default)]
pub struct Routing;

/// The questions waiting for the user's answer: the notices of kind
/// `Ask` kept and not resolved, oldest first. The Decisions panel shows
/// them, and its badge counts them.
pub fn asks(app: &AppHandle) -> Vec<egui_pop::model::notice::Kept> {
    app.notices()
        .into_iter()
        .filter(|k| k.notice.kind == egui_pop::model::notice::Kind::Ask && !k.resolved)
        .collect()
}

impl NoticeRouting for Routing {
    fn route(&self, notice: &Notice, cx: &RouteCx) -> Route {
        route(notice, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relayed_fact_is_its_nodes() {
        assert_eq!(
            Source::of_fact("relayed:cloudy", Source::Background),
            Source::Node("cloudy".into())
        );
        assert_eq!(
            Source::of_fact("helios", Source::Background),
            Source::Background
        );
        let n = from(Notice::error("x"), &Source::Node("cloudy".into()));
        assert_eq!(n.origin, Origin::Node);
        assert_eq!(n.node.as_deref(), Some("cloudy"));
    }

    #[test]
    fn background_failures_go_to_the_bell_and_user_information_has_no_toast() {
        let cx = RouteCx::default();
        let bg = from(Notice::error("x"), &Source::Background);
        let r = route(&bg, &cx);
        assert!(
            r.has(&Surface::StatusBadge) && !r.has(&Surface::Toast),
            "{r:?}"
        );
        let info = from(Notice::info("x"), &Source::User);
        assert!(!route(&info, &cx).has(&Surface::Toast));
        let offer = info.action_with("library.show", "Show", serde_json::json!({ "ids": [] }));
        assert!(route(&offer, &cx).has(&Surface::Toast), "an offer toasts");
        let done = from(Notice::success("x"), &Source::Background);
        assert!(
            !route(&done, &cx).has(&Surface::Toast),
            "background is quiet"
        );
        let failed = from(Notice::error("x"), &Source::User);
        assert!(route(&failed, &cx).has(&Surface::Toast));
        let windowed = failed.place(IN_WINDOW);
        assert!(!route(&windowed, &cx).has(&Surface::Toast));
    }

    #[test]
    fn a_failed_job_is_background_or_its_nodes_and_carries_the_job() {
        let local = JobFailure {
            id: "export-3".into(),
            title: "Export".into(),
            error: Some("the disk is full".into()),
            by_user: false,
        };
        let n = job_failed(&local, "Export failed".into(), "Show".into());
        assert_eq!(n.origin, Origin::Background);
        assert_eq!(n.subject.as_deref(), Some("job:export-3"));
        assert_eq!(n.reason.as_deref(), Some("the disk is full"));
        assert!(
            n.details
                .as_deref()
                .is_some_and(|d| d.contains("job: export-3"))
        );
        assert_eq!(n.actions[0].id, crate::send_to::COMMAND);
        assert_eq!(
            n.actions[0].args["template"],
            crate::panel_registry::ACTIVITY
        );
        assert_eq!(n.actions[0].args["item"]["job"], "export-3");
        assert!(!route(&n, &RouteCx::default()).has(&Surface::Toast));
        let mine = JobFailure {
            by_user: true,
            ..local.clone()
        };
        let n = job_failed(&mine, "Export failed".into(), "Show".into());
        assert_eq!(n.origin, Origin::User);
        assert!(
            route(&n, &RouteCx::default()).has(&Surface::Toast),
            "the user waits on it"
        );
        let remote = JobFailure {
            id: "node:cloudy/backup-1".into(),
            by_user: true,
            ..local
        };
        let n = job_failed(&remote, "Backup failed".into(), "Show".into());
        assert_eq!(n.origin, Origin::Node);
        assert_eq!(n.node.as_deref(), Some("cloudy"));
        let r = route(&n, &RouteCx::default());
        assert!(
            r.has(&Surface::StatusBadge) && !r.has(&Surface::Toast),
            "{r:?}"
        );
    }

    #[test]
    fn a_lost_gpu_toasts_and_other_system_failures_do_not() {
        let cx = RouteCx::default();
        let lost = from(Notice::error("GPU lost"), &Source::System).subject(GPU_LOST);
        assert!(route(&lost, &cx).has(&Surface::Toast));
        let crash = from(Notice::error("Helios closed"), &Source::System)
            .subject(crash_subject("/x/report-1.json"));
        let r = route(&crash, &cx);
        assert!(
            r.has(&Surface::StatusBadge) && !r.has(&Surface::Toast),
            "{r:?}"
        );
        let ask = from(Notice::warning("Keep both?"), &Source::Background).ask();
        assert!(route(&ask, &cx).has(&Surface::Decisions));
    }

    #[test]
    fn a_told_failure_keeps_its_words_and_a_text_gets_the_generic_hint() {
        let told = CommandError::new("cloudy was not added")
            .reason("No route to it.")
            .hint("Check that cloudy is on.");
        let e = command_error(Some(told.clone()), "ignored", "generic".into());
        assert_eq!(e, told);
        let e = command_error(None, "boom", "generic".into());
        assert!(!e.user);
        assert_eq!(e.headline, "boom");
        assert_eq!(e.hint.as_deref(), Some("generic"));
        let e = command_error(
            Some(CommandError::technical("boom")),
            "boom",
            "generic".into(),
        );
        assert_eq!(e.hint.as_deref(), Some("generic"));
        assert_ne!(next_failure(), next_failure());
    }
}
