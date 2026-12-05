//! The update check on the desktop ([`crate::updates`]): its page is the
//! Settings app's Health › Updates, declared and drawn by the Settings
//! app from these commands (`crate::config::manifest`), never by the
//! shell.
//!
//! - `help.updates` (Help › Check for updates…) runs the check now, the
//!   setting off or not, and opens the page; `{"check": false}` opens it
//!   only (the Decisions entry's action).
//! - `update.checkNow`: runs the check now (the page's button).
//! - `update.state` (read-only): this version, the latest, how it stands,
//!   how to update this package and what is new ([`crate::updates::answer`]).
//! - `update.copy` (`{"line"}`): puts a line of the instruction on the
//!   clipboard. Nothing is ever run.
//!
//! The setting `updates.check` (`off` by default) runs it in the
//! background a while after start, then daily or weekly.
//!
//! On the bus: a check ending says `update.checked` (starting,
//! `update.checking`), on the journal and to the Settings app's reads;
//! and the hook point [`UpdateStatus`] (`helios.update.status`) passes
//! its result to its listeners in order: `helios.update.status-bar` (the
//! status bar's symbol, shown only when an update is available, the
//! reason in its tooltip), then `helios.update.decisions` (one Decisions
//! entry, "Update to X.Y.Z", which opens the page). No popup: a failed
//! check shows nothing but the page's "Could not check".

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use egui::Context as Egui;
use egui_pop::api::bus::bus_contract::{Bus, ListenOpts, Point, PointDecl, PointId, Refused};
use egui_pop::model::notice::{Notice, NoticeId};
use helios_core::Message;
use helios_shell::handback::{Handback, Wakes as _};
use serde_json::{Value, json};

use super::Shell;
use crate::updates::{self, Config, Frequency, State};

/// Help › Check for updates…: runs the check, opens the page.
pub const COMMAND: &str = "help.updates";
/// Runs the check now.
pub const CHECK_NOW: &str = "update.checkNow";
/// The check's state (read-only).
pub const STATE: &str = "update.state";
/// Copies a line of the instruction.
pub const COPY: &str = "update.copy";
/// The Updates page in the Settings app.
pub const PAGE: &str = "health/updates";
/// The status bar's symbol.
pub const BADGE: &str = "helios.update.badge";
/// The Decisions entry's subject, before the version.
pub const SUBJECT: &str = "update:";

/// The hook point a check's result passes through.
pub const STATUS_POINT: &str = "helios.update.status";
/// The owner of the update check's listeners on the bus.
pub const BUS_OWNER: &str = "helios.update";
/// The listener setting the status bar's symbol.
pub const STATUS_LISTENER: &str = "helios.update.status-bar";
/// The listener raising the Decisions entry.
pub const DECISIONS_LISTENER: &str = "helios.update.decisions";
/// Said on the journal when a check ends.
pub const CHECKED: &str = "update.checked";
/// Said on the journal when a check starts.
pub const CHECKING: &str = "update.checking";

/// How often the page's answer is made again while nothing changes ("5
/// minutes ago" moves on).
const REFRESH: Duration = Duration::from_mins(1);

/// The hook point a check's result passes through once read
/// (`helios.update.status`): each listener fills its part of what the
/// desktop then shows, in their declared order.
pub struct UpdateStatus;

impl Point for UpdateStatus {
    const ID: PointId = PointId::new(STATUS_POINT);
    type Input = Checked;
    type Value = Shown;
}

/// What a check says, for [`UpdateStatus`]'s listeners.
#[derive(Clone, Debug, Default)]
pub struct Checked {
    /// The running version.
    pub running: String,
    /// The version to update to, when one is available for this package.
    pub available: Option<String>,
}

/// What [`UpdateStatus`]'s listeners say the desktop shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    /// Whether the status bar's listener ran.
    pub badge_set: bool,
    /// The symbol: the version out, and the running one.
    pub badge: Option<(String, String)>,
    /// Whether the Decisions listener ran.
    pub ask_set: bool,
    /// The Decisions entry: the version to update to.
    pub ask: Option<String>,
}

/// The update check's points, its contract with the application's bus.
pub const POINTS: &[PointDecl] = &[PointDecl::of::<UpdateStatus>(
    "An update check's result, read: what the desktop shows of it",
)];

/// The listeners of [`UpdateStatus`] on `bus`, in order: the status
/// bar's symbol, then the Decisions entry.
pub fn listen(bus: &dyn Bus) {
    for refused in egui_pop::api::bus::bus_contract::declare_all(bus, POINTS) {
        if !matches!(refused, Refused::AlreadyDeclared { .. }) {
            log::error!(target: "helios", "update: {refused}");
        }
    }
    let opts = || ListenOpts::new().owner(BUS_OWNER);
    bus.unlisten(&UpdateStatus::ID, STATUS_LISTENER);
    bus.unlisten(&UpdateStatus::ID, DECISIONS_LISTENER);
    let badge = bus.listen::<UpdateStatus>(STATUS_LISTENER, opts(), |c, s| {
        s.badge_set = true;
        s.badge = c.available.clone().map(|v| (v, c.running.clone()));
        Ok(())
    });
    let ask =
        bus.listen::<UpdateStatus>(DECISIONS_LISTENER, opts().after(STATUS_LISTENER), |c, s| {
            s.ask_set = true;
            s.ask.clone_from(&c.available);
            Ok(())
        });
    for e in [badge.err(), ask.err()].into_iter().flatten() {
        log::error!(target: "helios", "update: {e}");
    }
}

/// The update check's state, kept by the shell.
#[derive(Default)]
pub(crate) struct UpdatesPage {
    /// Where and what it asks; the desktop's own until set.
    config: Option<Config>,
    /// What the worker hands back.
    state: Handback<State>,
    /// The check runs the page last showed, and whether one was under way.
    seen: (u64, bool),
    /// When the shell first ticked: the first automatic check waits.
    started: Option<Instant>,
    /// The bus's listeners are on, and `update.state` registered.
    wired: bool,
    /// The context, for the clipboard.
    ctx: Option<Egui>,
    /// The Decisions entry raised: its version and notice.
    ask: Option<(String, NoticeId)>,
    /// `update.state`'s answer, and when it was made.
    answer: Arc<Mutex<Value>>,
    answered: Option<Instant>,
}

impl Shell {
    /// Checks with `config` (the desktop gives GitHub and this copy's
    /// package; tests a stub server and a package of theirs). Before it,
    /// the desktop's own is made at the first need.
    pub fn set_updates(&mut self, config: Config) {
        if let Some(cache) = &config.cache {
            let kept = updates::Cache::load(cache);
            self.core.updates.state.deliver(|s| s.cache = kept);
        }
        self.core.updates.config = Some(config);
    }

    /// The update check's state now.
    pub fn update_state(&self) -> State {
        self.core.updates.state.read(Clone::clone)
    }

    /// The config; until one is set, the desktop's own without a cache
    /// file (a shell the desktop did not set up keeps nothing on disk).
    fn update_config(&mut self) -> &Config {
        self.core
            .updates
            .config
            .get_or_insert_with(|| Config::desktop(None))
    }

    /// The setting, as the Settings app keeps it (off by default).
    fn update_frequency(&self) -> Frequency {
        let store = self.core.app.handle().store();
        let store = store.lock().unwrap_or_else(PoisonError::into_inner);
        store
            .get(&format!("settings/{}", updates::SETTING))
            .and_then(|e| e.value.as_text().map(Frequency::of))
            .unwrap_or_default()
    }

    /// Starts a check, unless one is under way. Whether one started.
    pub(super) fn update_check_now(&mut self) -> bool {
        let config = self.update_config().clone();
        let state = self.core.updates.state.clone();
        let started = state.deliver(|s| !std::mem::replace(&mut s.checking, true));
        started && updates::spawn(&config, &state)
    }

    /// `help.updates`: the check now (unless `check` is false), and the
    /// Settings app at Health › Updates.
    pub(super) fn open_updates(&mut self, args: &Value) -> Result<Value, String> {
        let started = args["check"].as_bool() != Some(false) && self.update_check_now();
        self.update_answer(None);
        self.open_settings_page(PAGE)?;
        Ok(json!({ "started": started }))
    }

    /// `update.copy`: the line on the clipboard.
    pub(super) fn update_copy(&mut self, args: &Value) -> Result<Value, String> {
        let line = args["line"].as_str().ok_or("`line` is missing")?;
        let ctx = self.core.updates.ctx.as_ref().ok_or("no window yet")?;
        ctx.copy_text(line.to_owned());
        Ok(json!({ "copied": line }))
    }

    /// Whether the Settings app is open on Health › Updates.
    pub fn updates_page_open(&self) -> bool {
        let app = self.core.app.handle();
        app.service(&egui_pop::api::admin::ADMIN).is_some_and(|a| {
            let (scope, section, _) = a.shown();
            a.is_open()
                && scope.as_deref() == Some("health")
                && section.is_some_and(|s| s.ends_with("updates"))
        })
    }

    /// Makes `update.state`'s answer again; `said`, the event saying
    /// why, goes on the journal and to the Settings app's reads.
    fn update_answer(&mut self, said: Option<&str>) {
        let config = self.update_config().clone();
        let state = self.update_state();
        let t = |m: Message| self.text(m);
        let answer = updates::answer(&t, &config, &state, updates::now_secs());
        *self
            .core
            .updates
            .answer
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = answer;
        self.core.updates.answered = Some(Instant::now());
        if let Some(name) = said {
            self.core
                .app
                .handle()
                .publish("helios", None, name, Value::Null);
            self.read_fact(name);
        }
    }

    /// A check ended: its result passed through [`UpdateStatus`]'s
    /// listeners, then shown: the status bar's symbol, the Decisions
    /// entry raised for a new version and resolved once none is.
    fn update_shown(&mut self) {
        let config = self.update_config().clone();
        let available = self
            .core
            .updates
            .state
            .read(|s| updates::available(&config, &s.cache))
            .map(|v| v.to_string());
        let handle = self.core.app.handle().clone();
        let altered = handle.bus().alter::<UpdateStatus>(
            Checked {
                running: config.running.to_string(),
                available,
            },
            Shown::default(),
        );
        for failure in &altered.failures {
            log::warn!(target: "helios", "update: {failure}");
        }
        let shown = altered.value;
        if shown.badge_set {
            self.core.status.borrow_mut().update = shown.badge;
        }
        if shown.ask_set {
            self.update_ask(shown.ask);
        }
    }

    /// The Decisions entry for `version`: raised once (one kept from an
    /// earlier run is taken over), the one of another version resolved.
    fn update_ask(&mut self, version: Option<String>) {
        let handle = self.core.app.handle().clone();
        if self
            .core
            .updates
            .ask
            .as_ref()
            .is_some_and(|(v, _)| Some(v) == version.as_ref())
        {
            return;
        }
        // Any other version's entry, from this run or an earlier one.
        let wanted = version.as_ref().map(|v| format!("{SUBJECT}{v}"));
        let mut kept = None;
        for k in crate::notices::asks(&handle) {
            let Some(subject) = k.notice.subject.as_deref() else {
                continue;
            };
            if !subject.starts_with(SUBJECT) {
                continue;
            }
            if Some(subject) == wanted.as_deref() && kept.is_none() {
                kept = Some(k.notice.id.clone());
            } else {
                handle.resolve_notice(k.notice.id.clone());
            }
        }
        self.core.updates.ask = None;
        let (Some(version), Some(subject)) = (version, wanted) else {
            return;
        };
        let id = kept.unwrap_or_else(|| {
            let running = self.update_config().running.to_string();
            let headline = self.text(
                Message::new("gui-update-ask", "Update to { $version }")
                    .with("version", version.as_str()),
            );
            let reason = self.text(
                Message::new(
                    "gui-update-ask-reason",
                    "Helios { $version } is out; this is { $running }.",
                )
                .with("version", version.as_str())
                .with("running", running),
            );
            let how = self.text(Message::new("gui-update-ask-how", "How to update"));
            handle.report(
                Notice::info(headline)
                    .ask()
                    .reason(reason)
                    .action_with(COMMAND, how, json!({ "check": false }))
                    .subject(subject)
                    .place(format!("settings/{PAGE}")),
            )
        });
        self.core.updates.ask = Some((version, id));
    }

    /// Before the bar is drawn: the listeners and `update.state` once,
    /// an automatic check when the setting says one is due, and what a
    /// check that started or ended changes.
    pub(super) fn updates_tick(&mut self, ctx: &Egui) {
        if self.core.updates.ctx.is_none() {
            self.core.updates.ctx = Some(ctx.clone());
            let ctx = ctx.clone();
            self.core
                .updates
                .state
                .set_wake(Arc::new(move || ctx.request_repaint()));
        }
        if !self.core.updates.wired {
            self.core.updates.wired = true;
            listen(&*self.core.app.handle().bus());
            if !self.has_command(STATE) {
                let answer = self.core.updates.answer.clone();
                let registered = self.register(
                    helios_shell::commands::CommandSpec::new(
                        STATE,
                        "The update check's state: this version, the latest, how it stands, how to update this copy and what is new",
                        "Help",
                    )
                    .read_only(),
                    move |_, _| Ok(answer.lock().unwrap_or_else(PoisonError::into_inner).clone()),
                );
                if let Err(e) = registered {
                    log::warn!("update: {e}");
                }
            }
            self.update_answer(None);
            // A result kept from an earlier run shows at once.
            self.update_shown();
        }
        let now = Instant::now();
        let started = *self.core.updates.started.get_or_insert(now);
        let frequency = self.update_frequency();
        let first_after = self.update_config().first_after;
        if now.duration_since(started) >= first_after {
            let due = self
                .core
                .updates
                .state
                .read(|s| (!s.checking).then(|| s.cache.next_due(frequency)).flatten());
            if due.is_some_and(|at| at <= updates::now_secs()) {
                self.update_check_now();
            } else if frequency != Frequency::Off {
                // Looked at again later, not every frame of an idle window.
                ctx.request_repaint_after(Duration::from_mins(1));
            }
        } else if frequency != Frequency::Off {
            ctx.request_repaint_after(first_after.saturating_sub(now.duration_since(started)));
        }
        let seen = self.core.updates.state.read(|s| (s.runs, s.checking));
        if seen != self.core.updates.seen {
            let ended = seen.0 != self.core.updates.seen.0;
            self.core.updates.seen = seen;
            self.update_answer(Some(if seen.1 { CHECKING } else { CHECKED }));
            if ended {
                self.update_shown();
            }
        } else if self
            .core
            .updates
            .answered
            .is_none_or(|at| at.elapsed() >= REFRESH)
        {
            self.update_answer(None);
        }
    }
}
