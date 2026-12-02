//! Notices by origin, headless through AccessKit: a job that fails in the
//! background raises no toast, rings the bell and carries its job (one a
//! person started here shows a toast), which
//! the Activity focus links back to; a node's job carries its node; a
//! crash at the last start is a system notice offering the report, not a
//! toast; a GPU lost and not recovered still shows a toast; a question
//! waits in the Decisions panel, answered there.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use egui_pop::api::notices::PANEL_NOTICES;
use egui_pop::model::notice::{Kept, Notice, Origin as From, Severity};
use helios_core::jobs::Start;
use helios_gui::{Shell, headless, helios_panels};
use helios_shell::commands::CommandSpec;
use helios_vault::promises::{Promise, State};
use serde_json::json;

const WHY: &str = "the disk is full";

fn harness(shell: Shell) -> Harness<'static, Shell> {
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.run();
    h
}

fn frames(h: &mut Harness<'_, Shell>) {
    for _ in 0..3 {
        h.run();
    }
}

/// Job `id` starts as `title` and fails, as the shell's jobs say it.
fn job_fails(h: &mut Harness<'_, Shell>, id: &str, title: &str) {
    let job = h.state().jobs().start(Start::new(id, title, "backup"));
    job.failed(WHY);
    frames(h);
}

fn notice_about(h: &Harness<'_, Shell>, subject: &str) -> Kept {
    h.state()
        .app()
        .handle()
        .notices()
        .into_iter()
        .find(|k| k.notice.subject.as_deref() == Some(subject))
        .unwrap_or_else(|| panic!("no notice about {subject}"))
}

fn toasted(h: &Harness<'_, Shell>, text: &str) -> bool {
    h.state()
        .app()
        .handle()
        .service(&egui_pop::api::toasts::TOASTS)
        .unwrap()
        .shown()
        .iter()
        .any(|t| t.toast.text.contains(text))
}

/// The bell's button: "Notices", then its count.
fn bell_name(h: &Harness<'_, Shell>) -> String {
    h.query_all_by_role(Role::Button)
        .filter_map(|n| n.accesskit_node().label())
        .find(|l| l.starts_with("Notices"))
        .expect("the bell in the status bar")
}

/// A failed promise mirroring job `job`, as the node lists it.
fn failed_promise(id: &str, job: &str) -> Promise {
    Promise {
        id: id.into(),
        owner: job.into(),
        kind: "backup".into(),
        label: "Backup to the blue disk".into(),
        request: json!({ "origin": "node", "job": job }),
        state: State::Failed {
            reason: WHY.into(),
            retryable: false,
        },
        cancel_asked: false,
        attempts: 1,
        paused: None,
        created: 1_794_650_000,
        updated: 1_794_650_060,
    }
}

#[test]
fn a_failing_background_job_raises_no_toast_rings_the_bell_and_carries_its_job() {
    let mut h = harness(Shell::new(helios_panels(), None));
    job_fails(&mut h, "backup-7", "Backup to the blue disk");
    let raised = notice_about(&h, "job:backup-7").notice;
    assert_eq!(raised.origin, From::Background);
    assert_eq!(raised.severity, Severity::Error);
    assert_eq!(raised.headline, "Backup to the blue disk failed");
    assert_eq!(raised.reason.as_deref(), Some(WHY));
    assert!(
        raised
            .details
            .as_deref()
            .is_some_and(|d| d.contains("job: backup-7")),
        "{raised:?}"
    );
    let app = h.state().app().handle().clone();
    assert_eq!(app.notice_badge().errors, 1);
    assert!(!toasted(&h, "Backup to the blue disk"), "never a toast");
    // The bell rings, and opens the Notices panel.
    let bell = bell_name(&h);
    assert!(bell.contains('1'), "{bell:?}");
    h.get_by_role_and_label(Role::Button, &bell)
        .click_accesskit();
    frames(&mut h);
    assert!(app.panel_visible(&PANEL_NOTICES));
    // Its note's "Show in Activity" selects the job's promise there.
    h.state_mut()
        .show_activity_at(vec![failed_promise("promise-3", "backup-7")], 1_794_650_100);
    h.query_all_by_label(&raised.headline)
        .last()
        .expect("its row in the panel")
        .click_accesskit();
    frames(&mut h);
    h.get_by_role_and_label(Role::Button, "Show in Activity")
        .click_accesskit();
    frames(&mut h);
    let focus = h.state().activity_focus_state();
    assert_eq!(focus["open"], true, "{focus}");
    assert_eq!(focus["selected"], "promise-3", "{focus}");
    // The job's detail shows its notice, and leads back to the panel.
    h.get_by_role_and_label(Role::Button, "Open in Notices")
        .click_accesskit();
    frames(&mut h);
    let focus = h.state().activity_focus_state();
    assert_eq!(
        focus["linked"],
        json!([{ "command": "activity.openNotices", "args": null }]),
        "{focus}"
    );
    assert!(app.panel_visible(&PANEL_NOTICES));
}

#[test]
fn a_job_a_person_started_here_tells_its_failure_at_once() {
    let mut h = harness(Shell::new(helios_panels(), None));
    let job = h
        .state()
        .jobs()
        .start(Start::new("backup-8", "Backup to the red disk", "backup").origin("user"));
    job.failed(WHY);
    frames(&mut h);
    let raised = notice_about(&h, "job:backup-8").notice;
    assert_eq!(raised.origin, From::User);
    frames(&mut h);
    assert!(
        toasted(&h, "Backup to the red disk"),
        "the user waits on it"
    );
}

#[test]
fn a_node_s_failed_job_carries_its_node() {
    let mut h = harness(Shell::new(helios_panels(), None));
    // As a node's relay republishes its jobs: `node:<name>/<id>`.
    job_fails(&mut h, "node:cloudy/backup-1", "Backup of cloudy");
    let raised = notice_about(&h, "job:node:cloudy/backup-1").notice;
    assert_eq!(raised.origin, From::Node);
    assert_eq!(raised.node.as_deref(), Some("cloudy"));
    assert_eq!(h.state().app().handle().notice_badge().errors, 1);
    assert!(!toasted(&h, "Backup of cloudy"), "never a toast");
}

#[test]
fn a_crash_at_the_last_start_is_a_system_notice_not_a_toast() {
    use egui_pop::platform::crash::{self, CrashPlugin, Report};
    let dir = std::env::temp_dir().join(format!(
        "helios-gui-notice-origins-crash-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    // A session that died: its marker and its panic stay.
    crash::simulate(
        &dir,
        4_000_000,
        &Report::panic("Helios", "0", "index out of bounds"),
    )
    .unwrap();
    let shell = Shell::builder(helios_panels(), None)
        .plugin(CrashPlugin::new("Helios", "0").dir(&dir).hook(false))
        .build();
    let mut h = harness(shell);
    frames(&mut h);
    let app = h.state().app().handle().clone();
    let raised = app
        .notices()
        .into_iter()
        .find(|k| {
            k.notice
                .subject
                .as_deref()
                .is_some_and(|s| s.starts_with("crash:"))
        })
        .expect("the crash offered as a notice")
        .notice;
    assert_eq!(raised.origin, From::System);
    assert!(
        raised.headline.contains("closed unexpectedly"),
        "{raised:?}"
    );
    assert!(
        raised
            .details
            .as_deref()
            .is_some_and(|d| d.contains("index out of bounds")),
        "{raised:?}"
    );
    assert_eq!(raised.actions[0].id, "crash.reveal");
    assert!(!toasted(&h, "closed unexpectedly"), "no toast");
    assert_eq!(app.notice_badge().errors, 1, "the bell rings");
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_gpu_lost_and_not_recovered_still_toasts() {
    use helios_core::Message;
    use helios_core::engine::GpuLost;
    use helios_core::module::Failure;
    let mut h = harness(Shell::new(helios_panels(), None));
    h.state().viewport().engine().bus().publish(
        "engine",
        None,
        &GpuLost {
            failure: Failure::DeviceLost,
            reason: "driver reset".into(),
            recovered: false,
            message: Message::new("engine-gpu-lost", "The GPU failed."),
        },
    );
    frames(&mut h);
    let raised = notice_about(&h, helios_gui::notices::GPU_LOST).notice;
    assert_eq!(raised.origin, From::System);
    // Routed notices are shown one per pass.
    frames(&mut h);
    assert!(toasted(&h, &raised.headline), "it changes what is seen");
}

#[test]
fn a_question_waits_in_the_decisions_panel_and_is_answered_there() {
    let answered = Arc::new(AtomicBool::new(false));
    let mut shell = Shell::new(helios_panels(), None);
    let said = answered.clone();
    shell
        .register(
            CommandSpec::new("testing.keep", "Keep both", "Testing"),
            move |_, _| {
                said.store(true, Ordering::SeqCst);
                Ok(json!(null))
            },
        )
        .unwrap();
    let mut h = harness(shell);
    let app = h.state().app().handle().clone();
    app.report(
        Notice::warning("Two copies of IMG_0042 differ")
            .origin(From::Background)
            .ask()
            .action_with("testing.keep", "Keep both", json!({ "photo": 42 })),
    );
    frames(&mut h);
    assert_eq!(helios_gui::notices::asks(&app).len(), 1);
    assert!(!toasted(&h, "IMG_0042"), "a question never pops up");
    app.run(
        egui_pop::api::workbench::panel_menu::CMD_PANEL_OPEN.clone(),
        json!({ "panel": helios_gui::decisions::PANEL }),
    );
    frames(&mut h);
    assert!(h.query_by_label("Two copies of IMG_0042 differ").is_some());
    h.get_by_role_and_label(Role::Button, "Keep both")
        .click_accesskit();
    frames(&mut h);
    assert!(answered.load(Ordering::SeqCst), "its answer ran");
}
