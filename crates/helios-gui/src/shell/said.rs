//! What the shell's local listeners of the bus say, without the shell at
//! hand.
//!
//! A local listener (`listen_local`, run on the interface's thread inside
//! the emit) holds `Rc` handles, not `&mut Shell`. A [`Teller`] gives it
//! the shell's words (its language), its notices, and the record of what
//! was said: the notes and notices it leaves in [`Said`], which the shell
//! takes into its own ([`super::Shell::absorb_said`]) once the emit
//! returns. What the person sees (the notice, raised on the bus) is
//! reported by the listener itself.

use std::cell::RefCell;
use std::rc::Rc;

use egui_pop::api::app::AppHandle;
use helios_core::Message;

use crate::dialogs::{Level, Notice};

/// The notes and notices local listeners left, until the shell takes
/// them in.
#[derive(Default)]
pub(super) struct Said {
    pub(super) notes: Vec<String>,
    /// Their `at` set as the shell takes them in.
    pub(super) notices: Vec<Notice>,
}

/// The shell's words, notices and record, for a local listener.
#[derive(Clone)]
pub(super) struct Teller {
    pub(super) i18n: egui_pop::i18n::I18n,
    pub(super) app: AppHandle,
    pub(super) said: Rc<RefCell<Said>>,
}

impl Teller {
    /// A message in the shell's language, else its English.
    pub(super) fn text(&self, m: impl Into<Message>) -> String {
        helios_i18n::message(&self.i18n, &m.into())
    }

    /// Reports `notice` (said as `text`, its catalogue key `key`) and
    /// keeps it, with the command it offers (`action`: label, command).
    /// The routing table picks where it shows.
    pub(super) fn report(
        &self,
        level: Level,
        (text, key): (String, String),
        notice: egui_pop::model::notice::Notice,
        action: Option<(String, String)>,
    ) {
        self.app.report(notice);
        self.notice(Notice {
            level,
            text,
            key,
            action,
            at: 0.0,
            report: None,
            failure: None,
        });
    }

    /// `notice` kept (and its text in the notes).
    pub(super) fn notice(&self, notice: Notice) {
        let mut said = self.said.borrow_mut();
        said.notes.push(notice.text.clone());
        said.notices.push(notice);
    }

    /// As [`super::Shell::notify_from`], unlogged: a notice of `level`
    /// from `source`, raised once (`AppHandle::report`) and shown where
    /// the routing table puts it; a failure offers its details and its
    /// bug report (this failure's).
    pub(super) fn notify_unlogged(
        &self,
        source: crate::notices::Source,
        level: Level,
        message: Message,
    ) {
        let report = (level == Level::Error)
            .then(|| crate::report::Context::default().cause(message.english.clone()));
        let text = self.text(message.clone());
        let failure = report.as_ref().map(|_| crate::notices::next_failure());
        let label = report
            .as_ref()
            .map(|_| self.text(Message::new("gui-notice-report", "Bug report")));
        let mut raised = crate::notices::from(
            egui_pop::model::notice::Notice::new(crate::notices::severity(level), text.clone()),
            &source,
        );
        if let Some(r) = &report {
            raised = raised.details(crate::notices::details(r));
        }
        if let (Some(l), Some(f)) = (&label, failure) {
            raised = raised.action_with(
                super::NOTICE_DETAILS,
                l.clone(),
                crate::notices::failure_args(f),
            );
        }
        self.app.report(raised);
        self.notice(Notice {
            level,
            text,
            key: message.key,
            action: label.map(|label| (label, super::NOTICE_DETAILS.to_string())),
            at: 0.0,
            report,
            failure,
        });
    }

    /// As [`super::Shell::notify`]: written to the log file too.
    pub(super) fn notify(&self, source: crate::notices::Source, level: Level, message: Message) {
        crate::log_panel::write(level, &message);
        self.notify_unlogged(source, level, message);
    }
}
