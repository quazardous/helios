//! Jobs on the desktop: what runs in the background, followed in
//! egui-pop's jobs centre.
//!
//! - Helios's background work (an export, a batch, the GPU calibration,
//!   an import) reports through [`helios_core::jobs`]: `helios.job.*` events on
//!   the shell's bus, which egui-pop reads as its journal. The shell's
//!   [`Jobs`] is [`Shell::jobs`](crate::Shell::jobs); work started in the
//!   desktop's process reports there.
//! - egui-pop's [`JobsPlugin`] folds the events into its jobs model: the
//!   jobs centre (the Jobs panel and the status bar's popover, a bar,
//!   "n of m", the item, the time left, Cancel), the status bar's jobs
//!   item, and each job's log console (`JobConsolesPlugin`, a terminal
//!   over the job's `helios.job.log` lines).
//! - Cancel runs `job.cancel` in the desktop's process ([`plugin`]):
//!   [`Jobs::cancel`], which stops the job the way it gave when it
//!   started; a node's job (`node:<name>/<id>`) is cancelled on its node,
//!   `job.cancel` sent to the node's control endpoint by its relay; a job
//!   of a node linked to a followed one (`node:<vault id>/<id>`) is asked
//!   through the followed node (`nodes.request`, `helios.job.cancel`),
//!   offered only when that node granted it. Pause
//!   and resume run [`Jobs::pause`] for a job that offered it (the image
//!   map's `map` job); retry is refused: no Helios job offers it yet.
//! - A long job that ends while no Helios window has the focus says so
//!   on the desktop ([`Ended`], from the journal's `helios.job.*` events alone,
//!   then `platform::job_finished`), whoever
//!   started it: a window, the node on its own (a backup, the health
//!   check's schedule), an agent, or a followed node (its relayed jobs).
//! - A connected node's jobs come through a relay ([`crate::relay`]),
//!   ids `node:<name>/<id>`; the ones of a node lost for too long are
//!   taken out of the jobs centre ([`Forgotten`]).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use egui_pop::api::AppHandle;
use egui_pop::api::host::Seq;
use egui_pop::api::jobs::JobsPlugin;
use egui_pop::core::ui::{TextRole, Tone, UiPop as _};
use egui_pop::model::jobs::Request;
use helios_core::Message;
use helios_core::jobs::Jobs;
use serde_json::json;

use crate::platform::{Job, JobEnd};

/// egui-pop's jobs plugin over Helios's jobs: the job commands run in
/// this process, a cancel through `jobs`, or, for a node's job, on that
/// node through its relay in `relays`.
pub fn plugin(jobs: Jobs, relays: Relays) -> JobsPlugin {
    JobsPlugin::default().run_locally(move |_, request, id| match request {
        Request::Cancel => match crate::relay::split_node_job(id) {
            Some((node, own)) => {
                let relays = relays.borrow();
                match relays.get(node) {
                    Some(relay) => relay.cancel(own),
                    // A node linked to a followed one (`node:<vault id>`):
                    // asked through it, run there only under its grant.
                    None => relays
                        .values()
                        .map(|relay| relay.cancel_linked(node, own))
                        .find(Result::is_ok)
                        .unwrap_or_else(|| {
                            Err(format!("node `{node}` is not followed nor linked any more"))
                        }),
                }
            }
            None => jobs.cancel(id).map(|()| json!({ "cancelling": id })),
        },
        Request::Pause | Request::Resume if crate::relay::split_node_job(id).is_none() => jobs
            .pause(id, matches!(request, Request::Pause))
            .map(|()| json!({ "pausing": id })),
        Request::Pause | Request::Resume | Request::Retry => {
            Err(format!("job `{id}` cannot be paused, resumed or retried"))
        }
    })
}

/// The jobs' ends seen in the journal, for the desktop notification.
/// What each job is (its title, its kind, whether it is inside another)
/// comes from its `helios.job.started`, heard in the same journal: it needs no
/// jobs centre.
#[derive(Debug, Default)]
pub struct Ended {
    seen: Seq,
    /// A backup job ended since [`Ended::take_backups`].
    backups: bool,
    /// The jobs started and not ended yet, by id.
    running: BTreeMap<String, Started>,
    /// The jobs that failed since [`Ended::take_failures`], oldest first.
    failures: Vec<crate::notices::JobFailure>,
}

/// What a job's `helios.job.started` said of it.
#[derive(Debug)]
struct Started {
    title: String,
    kind: String,
    child: bool,
    /// A person started it from this desktop (`origin`: `user`).
    by_user: bool,
}

impl Ended {
    /// Starts after what the journal holds now.
    pub fn after(seq: Seq) -> Self {
        Self {
            seen: seq,
            ..Self::default()
        }
    }

    /// Whether a backup job ended (or failed) since the last call: seen
    /// by [`Ended::take`].
    pub fn take_backups(&mut self) -> bool {
        std::mem::take(&mut self.backups)
    }

    /// The jobs that failed since the last call, as [`Ended::take`] heard
    /// them: each becomes a notice (`crate::notices::job_failed`). Left
    /// out, as from the ends: a job inside another, the node's upkeep;
    /// and an import or an export a person asked for here, which say
    /// their own end.
    pub fn take_failures(&mut self) -> Vec<crate::notices::JobFailure> {
        std::mem::take(&mut self.failures)
    }

    /// The jobs that ended since the last call, whoever started them (a
    /// window, the node on its own, an agent, a node the desktop follows
    /// through its relay): how, and how long they took. Left out: a job
    /// inside another (an export of a batch: the batch says it), and the
    /// node's background upkeep (`platform::QUIET_KINDS`). The title and,
    /// when the end lacks it, the kind come from the job's start, else
    /// its id.
    pub fn take(&mut self, app: &AppHandle) -> Vec<JobEnd> {
        let mut ends = Vec::new();
        for e in app.events_since(self.seen) {
            self.seen = e.seq;
            if let Some(end) = self.hear(&e.name, &e.data) {
                ends.push(end);
            }
        }
        ends
    }

    /// Folds one journal event, by its fact kind: a job's end, said.
    fn hear(&mut self, name: &str, data: &serde_json::Value) -> Option<JobEnd> {
        let id = data["id"].as_str().unwrap_or_default();
        let ok = match name {
            helios_core::jobs::STARTED => {
                self.running.insert(
                    id.to_string(),
                    Started {
                        title: data["title"].as_str().unwrap_or(id).to_string(),
                        kind: data["kind"].as_str().unwrap_or_default().to_string(),
                        child: data["parent"].is_string(),
                        by_user: data["origin"] == crate::notices::BY_USER,
                    },
                );
                return None;
            }
            helios_core::jobs::CANCELLED => {
                self.running.remove(id);
                return None;
            }
            helios_core::jobs::FINISHED => true,
            helios_core::jobs::FAILED => false,
            _ => return None,
        };
        let known = self.running.remove(id);
        let kind = data["kind"]
            .as_str()
            .map(str::to_string)
            .or_else(|| known.as_ref().map(|j| j.kind.clone()))
            .unwrap_or_default();
        if kind == helios_library::backup::KIND {
            self.backups = true;
        }
        if known.as_ref().is_some_and(|j| j.child) {
            return None;
        }
        let job = Job::of_kind(&kind)?;
        let by_user = known.as_ref().is_some_and(|j| j.by_user);
        let title = known.map_or_else(|| id.to_string(), |j| j.title);
        // An import says its own end (`import.toast`), and so does an
        // export a person asked for here (its end, from the user, offers
        // the folder and carries the job): no second notice.
        let said = job == Job::Import || (by_user && matches!(job, Job::Export | Job::Batch));
        if !ok && !said {
            self.failures.push(crate::notices::JobFailure {
                id: id.to_string(),
                title: title.clone(),
                error: data["error"].as_str().map(str::to_string),
                by_user,
            });
        }
        let outcome = if ok {
            Ok(title)
        } else {
            Err(data["error"]
                .as_str()
                .map_or_else(|| title.clone(), |why| format!("{title}: {why}")))
        };
        Some(JobEnd {
            job,
            outcome,
            seconds: data["seconds"].as_f64().unwrap_or(0.0),
        })
    }
}

/// The nodes the desktop follows, by name.
pub type Relays = Rc<RefCell<BTreeMap<String, crate::relay::Relay>>>;

/// The node jobs a relay forgot (`helios.node.jobs_forgotten` in the journal),
/// taken out of the jobs centre.
#[derive(Debug, Default)]
pub struct Forgotten {
    seen: Seq,
    /// Not yet ended in the jobs centre's model when asked: tried again
    /// next frame.
    pending: Vec<String>,
}

impl Forgotten {
    /// Starts after what the journal holds now.
    pub fn after(seq: Seq) -> Self {
        Self {
            seen: seq,
            pending: Vec::new(),
        }
    }

    /// Takes the jobs forgotten since the last call out of the jobs
    /// centre (with their children); how many went.
    pub fn take(&mut self, app: &AppHandle) -> usize {
        for e in app.events_since(self.seen) {
            self.seen = e.seq;
            if e.name == crate::relay::FORGOTTEN {
                self.pending.extend(
                    e.data["ids"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|id| id.as_str().map(str::to_string)),
                );
            }
        }
        let Some(centre) = app.service(&egui_pop::api::jobs::JOBS) else {
            self.pending.clear();
            return 0;
        };
        // The centre folds the journal at its own point of the frame, so
        // it may have folded a parent's end and not yet its child's (the
        // relay thread publishes them one after the other). Dismissing the
        // parent keeps a child still going on as a top-level job (egui-pop's
        // `Jobs::dismiss`); the child is forgotten too, so it goes once its
        // own end is folded.
        let mut gone = 0;
        self.pending.retain(|id| match centre.job(id) {
            None => false,
            Some(_) if centre.dismiss(id) => {
                gone += 1;
                false
            }
            // Still going on: its end is not folded yet.
            Some(_) => true,
        });
        gone
    }
}

/// What Helios says in the status bar, beside egui-pop's items (the jobs
/// item): keys pending, a recording, the last note, or while a mask
/// handle is hovered its gestures; and what the title bar's global items
/// show beside the jobs (`crate::caption`). The shell sets it each
/// frame; the status bar's and the title bar's blocks draw it.
#[derive(Clone, Debug, Default)]
pub struct StatusLine {
    pub recording: bool,
    pub note: Option<String>,
    /// The gestures of the mask handle under the pointer, said in place
    /// of the note.
    pub hint: Option<String>,
    /// The decisions waiting for an answer (the stack suggestions).
    pub decisions: usize,
    /// The open image's decisions waiting (the Decisions panel's cards),
    /// and how many of them wait for a person rather than a model.
    pub pending_decisions: usize,
    pub decisions_for_a_person: usize,
    /// The profile in use.
    pub profile: String,
    /// The data profile this Helios runs on (`--profile NAME`), when it
    /// is not the default one (`crate::data_profile`).
    pub data_profile: Option<String>,
    /// The health check's worst finding needing attention, and how many
    /// need it (`crate::shell::health`); `None` while all is well.
    pub health: Option<(helios_health::Level, usize)>,
    /// A newer Helios available for this package, and the running
    /// version (`crate::shell` `updates`); `None` otherwise.
    pub update: Option<(String, String)>,
    /// The background tasks running and failed unseen
    /// (`crate::activity`); `None` while none runs and none failed.
    pub activity: Option<crate::activity::Summary>,
}

/// The status line, shared between the shell and its block.
pub type Status = Rc<RefCell<StatusLine>>;

/// Draws Helios's status line in egui-pop's status bar.
pub fn status_block(status: Status) -> impl FnMut(&mut egui::Ui, &AppHandle) + 'static {
    move |ui, app| {
        let line = status.borrow();
        // One line's height, whatever it says: the bar never changes
        // height (the viewport under it would move).
        ui.set_min_height(ui.spacing().interact_size.y);
        ui.horizontal_centered(|ui| {
            if let Some(name) = &line.data_profile {
                data_profile_badge(ui, name);
                ui.divider();
            }
            // Always there: quiet while nothing runs, so the Activity
            // focus (the history) opens from it at any time.
            crate::activity::indicator(ui, app, line.activity.as_ref());
            ui.divider();
            if let Some((level, count)) = line.health {
                health_badge(ui, app, level, count);
                ui.divider();
            }
            if let Some((latest, running)) = &line.update {
                update_badge(ui, app, latest, running);
                ui.divider();
            }
            if line.pending_decisions > 0 {
                decisions_badge(ui, app, &line);
                ui.divider();
            }
            if let Some(keys) = app.pending_keys() {
                ui.text_role(TextRole::Body, format!("{keys} …"));
                ui.divider();
            }
            if line.recording {
                ui.text_tone(Tone::Record, "● REC");
                ui.divider();
            }
            if let Some(said) = line.hint.as_ref().or(line.note.as_ref()) {
                ui.text_role(TextRole::Body, said);
            }
        });
    }
}

/// The id of the status bar's data profile badge.
pub const DATA_PROFILE_MARK: &str = "helios.status.data-profile";

/// The data profile badge: a symbol in the warning tone, the profile's
/// name and meaning in its tooltip and accessible name (the window's
/// title names it too). Shown only for a profile other than the default,
/// so a test profile is never taken for the real one.
fn data_profile_badge(ui: &mut egui::Ui, name: &str) {
    use egui_pop::core::indicator::{Indicator, Tone};
    let meaning = crate::i18n::text(
        ui.ctx(),
        Message::new(
            "gui-status-data-profile",
            "Profile “{ $name }”: its own settings, layout, caches, logs and library, not your usual ones",
        )
        .with("name", name),
    );
    ui.add(
        Indicator::text("◈")
            .tone(Tone::Warning)
            .id(DATA_PROFILE_MARK)
            .name(meaning.clone())
            .tooltip(meaning),
    );
}

/// The pending badge: how many of the open image's decisions wait, in
/// the warning tone while one waits for a person (the accent while they
/// all wait for a model). Shown only when one waits; a click opens the
/// Decisions panel.
fn decisions_badge(ui: &mut egui::Ui, app: &AppHandle, line: &StatusLine) {
    use egui_pop::core::indicator::{Indicator, Tone};
    let ctx = ui.ctx().clone();
    let meaning = crate::i18n::text(
        &ctx,
        Message::new(
            "gui-status-decisions",
            "{ $count } decisions wait for an answer",
        )
        .with("count", line.pending_decisions),
    );
    let action = crate::i18n::text(
        &ctx,
        Message::new("gui-status-decisions-show", "Show the decisions"),
    );
    let tone = if line.decisions_for_a_person > 0 {
        Tone::Warning
    } else {
        Tone::Accent
    };
    let r = ui.add(
        Indicator::count(line.pending_decisions as u64)
            .tone(tone)
            .id(crate::decisions::MARK)
            .name(meaning.clone())
            .tooltip(meaning)
            .interactive(action),
    );
    if r.clicked() {
        let _ = app.focus_panel(&egui_pop::model::ids::PanelId::from_static(
            crate::decisions::PANEL,
        ));
    }
}

/// The health badge: a warning sign and how many findings need
/// attention, in the warning tone, the danger one for a problem. A click
/// opens the Health page.
fn health_badge(ui: &mut egui::Ui, app: &AppHandle, level: helios_health::Level, count: usize) {
    use egui_pop::core::indicator::{Indicator, Tone};
    let ctx = ui.ctx().clone();
    let problem = level == helios_health::Level::Problem;
    let meaning = crate::i18n::text(
        &ctx,
        if problem {
            Message::new(
                "gui-status-health-problem",
                "Health check: { $count } findings need attention, a problem among them",
            )
        } else {
            Message::new(
                "gui-status-health-warning",
                "Health check: { $count } findings need attention",
            )
        }
        .with("count", count),
    );
    let action = crate::i18n::text(
        &ctx,
        Message::new("gui-status-health-show", "Open the health check"),
    );
    let (tone, sign) = if problem {
        (Tone::Danger, egui_pop::core::ui::Tone::Danger)
    } else {
        (Tone::Warning, egui_pop::core::ui::Tone::Warning)
    };
    ui.text_tone(sign, "⚠");
    let r = ui.add(
        Indicator::count(count as u64)
            .tone(tone)
            .id(crate::shell::HEALTH_BADGE)
            .name(meaning.clone())
            .tooltip(meaning)
            .interactive(action),
    );
    if r.clicked() {
        app.run(
            egui_pop::model::ids::CommandId::from_static(crate::shell::HEALTH_COMMAND),
            serde_json::Value::Null,
        );
    }
}

/// The update symbol: a newer Helios is out for this package, the
/// versions in its tooltip and accessible name. Shown only then; a click
/// opens the Updates page (no new check).
fn update_badge(ui: &mut egui::Ui, app: &AppHandle, latest: &str, running: &str) {
    use egui_pop::core::indicator::{Indicator, Tone};
    let ctx = ui.ctx().clone();
    let meaning = crate::i18n::text(
        &ctx,
        Message::new(
            "gui-status-update",
            "Helios { $latest } is out (this is { $running }): Help > Check for updates",
        )
        .with("latest", latest)
        .with("running", running),
    );
    let action = crate::i18n::text(
        &ctx,
        Message::new("gui-status-update-show", "Show how to update"),
    );
    let r = ui.add(
        Indicator::icon("phosphor:arrow-circle-up")
            .tone(Tone::Info)
            .id(crate::shell::UPDATE_BADGE)
            .name(meaning.clone())
            .tooltip(meaning)
            .interactive(action),
    );
    if r.clicked() {
        app.run(
            egui_pop::model::ids::CommandId::from_static(crate::shell::UPDATE_COMMAND),
            serde_json::json!({ "check": false }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_end_is_said_with_the_title_its_start_gave_and_a_child_is_not() {
        let mut ended = Ended::default();
        let started = |id: &str, kind: &str, parent: Option<&str>| {
            let mut d = json!({ "id": id, "title": format!("Title of {id}"), "kind": kind });
            if let Some(p) = parent {
                d["parent"] = json!(p);
            }
            d
        };
        assert!(
            ended
                .hear(
                    helios_core::jobs::STARTED,
                    &started("batch-1", "batch", None)
                )
                .is_none()
        );
        ended.hear(
            helios_core::jobs::STARTED,
            &started("export-1", "export", Some("batch-1")),
        );
        ended.hear(
            helios_core::jobs::STARTED,
            &started("backup-1", "backup", None),
        );
        // A child's end is its parent's to say.
        let child = json!({ "id": "export-1", "seconds": 1.0 });
        assert!(ended.hear(helios_core::jobs::FINISHED, &child).is_none());
        let end = ended
            .hear(
                helios_core::jobs::FINISHED,
                &json!({ "id": "batch-1", "seconds": 4.0 }),
            )
            .unwrap();
        assert_eq!(end.job, Job::Batch);
        assert_eq!(end.outcome, Ok("Title of batch-1".to_string()));
        let failed = ended
            .hear(
                helios_core::jobs::FAILED,
                &json!({ "id": "backup-1", "error": "the disk is full" }),
            )
            .unwrap();
        assert_eq!(
            failed.outcome,
            Err("Title of backup-1: the disk is full".to_string())
        );
        assert!(ended.take_backups(), "a backup ended");
        // Its failure, kept for its notice; once.
        assert_eq!(
            ended.take_failures(),
            [crate::notices::JobFailure {
                id: "backup-1".into(),
                title: "Title of backup-1".into(),
                error: Some("the disk is full".into()),
                by_user: false,
            }]
        );
        assert!(ended.take_failures().is_empty());
        // A job never heard starting is said by its id.
        let unknown = ended
            .hear(
                helios_core::jobs::FINISHED,
                &json!({ "id": "export-9", "kind": "export" }),
            )
            .unwrap();
        assert_eq!(unknown.outcome, Ok("export-9".to_string()));
        assert!(ended.running.is_empty());
    }
}
