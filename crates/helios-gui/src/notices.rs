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
//!   window) is shown there by the shell, not again in the main window.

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
    }
    route
}

/// [`route`] as a policy.
#[derive(Clone, Copy, Debug, Default)]
pub struct Routing;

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
