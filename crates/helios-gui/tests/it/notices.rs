//! Helios's notices on egui-pop's model, headless through AccessKit: a
//! background job's failure waits in the status bar's bell and the Notices
//! panel (no toast), with copyable details; a command's failure is a
//! `CommandError` notice with its hint, or with the handler's own reason
//! and hint when it told its failure in full; each failure's "Bug report"
//! opens its own report; an unseen error outlives a restart.

use std::path::{Path, PathBuf};

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use egui_pop::api::notices::PANEL_NOTICES;
use egui_pop::model::notice::{Origin as From, Severity};
use helios_gui::{Shell, headless, helios_panels};
use helios_shell::commands::{CommandSpec, Origin};
use serde_json::json;

const FAILURE: &str = "the card went away: /media/card/DCIM";

fn temp(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("helios-gui-notices-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The bell's button: "Notices", then its count.
fn bell_name(h: &Harness<'_, Shell>) -> String {
    h.query_all_by_role(Role::Button)
        .filter_map(|n| n.accesskit_node().label())
        .find(|l| l.starts_with("Notices"))
        .expect("the bell in the status bar")
}

/// An automatic import (not the user's) fails on its thread.
fn background_import_fails(h: &mut Harness<'_, Shell>) {
    h.state().import_ends().failed(
        &json!({ "origin": "auto", "paths": ["/media/card"] }),
        FAILURE,
    );
    for _ in 0..3 {
        h.run();
    }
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

#[test]
fn a_background_failure_waits_in_the_bell_and_the_notices_panel() {
    let mut h = headless::harness(Shell::new(helios_panels(), None), vec2(1280.0, 800.0));
    h.run();
    assert_eq!(bell_name(&h), "Notices");
    background_import_fails(&mut h);
    let app = h.state().app().handle().clone();
    let raised = app
        .notices()
        .into_iter()
        .find(|k| k.notice.headline.contains(FAILURE))
        .expect("the failure raised as a notice");
    assert_eq!(raised.notice.origin, From::Background);
    assert_eq!(raised.notice.severity, Severity::Error);
    // In the bell, never as a toast.
    assert_eq!(app.notice_badge().errors, 1);
    let name = bell_name(&h);
    assert!(name.contains('1'), "{name:?}");
    assert!(!toasted(&h, FAILURE), "background work never pops up");
    // The bell opens the Notices panel, which lists it and sees it.
    h.get_by_role_and_label(Role::Button, &name)
        .click_accesskit();
    for _ in 0..3 {
        h.run();
    }
    assert!(app.panel_visible(&PANEL_NOTICES));
    assert_eq!(app.notice_badge().count(), 0, "opening the panel sees it");
    // Its row opens its note: the details folded, and Copy.
    let headline = raised.notice.headline.clone();
    // The status bar says it too: the panel's row is the last drawn.
    h.query_all_by_label(&headline)
        .last()
        .expect("its row in the panel")
        .click_accesskit();
    h.run();
    h.run();
    h.get_by_label("Details").click_accesskit();
    h.run();
    let area = h.get_by_role(Role::MultilineTextInput);
    assert!(
        area.value().is_some_and(|v| v.contains(FAILURE)),
        "{:?}",
        area.value()
    );
    assert!(h.query_by_role_and_label(Role::Button, "Copy").is_some());
}

#[test]
fn a_command_failure_is_a_note_with_its_hint() {
    let mut shell = Shell::new(helios_panels(), None);
    shell
        .register(
            CommandSpec::new("testing.fail", "Fail", "Testing"),
            |_, _| Err("connect 192.168.1.12:7443: No route to host".to_string()),
        )
        .unwrap();
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.run();
    assert!(
        h.state_mut()
            .run("testing.fail", json!(null), Origin::User)
            .is_err()
    );
    h.run();
    let app = h.state().app().handle().clone();
    let raised = app
        .notices()
        .into_iter()
        .find(|k| k.notice.subject.as_deref() == Some("command:testing.fail"))
        .expect("the failure raised as a notice")
        .notice;
    assert_eq!(raised.origin, From::User);
    assert!(raised.headline.ends_with("did not work"), "{raised:?}");
    let hint = raised.hint.clone().expect("a hint");
    assert!(
        raised
            .details
            .as_deref()
            .is_some_and(|d| d.contains("No route to host")),
        "{raised:?}"
    );
    // The user's own failure shows at once, its hint with it.
    assert!(toasted(&h, &hint), "the toast says what to do");
    // Its note in the Notices panel: the headline, the hint.
    app.run(
        egui_pop::api::workbench::panel_menu::CMD_PANEL_OPEN.clone(),
        json!({ "panel": PANEL_NOTICES.as_str() }),
    );
    for _ in 0..3 {
        h.run();
    }
    assert!(app.panel_visible(&PANEL_NOTICES));
    h.get_by_label(&raised.headline).click_accesskit();
    h.run();
    h.run();
    assert!(h.query_by_label(&hint).is_some(), "the note says its hint");
}

/// A plugin's command whose handler tells its failure in full
/// (`Call::fail`): a headline, a reason, a hint, details.
struct Telling;

const TOLD: &str = "testing.told";
const TOLD_HEADLINE: &str = "cloudy was not added";
const TOLD_REASON: &str = "The network found no route to it.";
const TOLD_HINT: &str = "Check that cloudy is on and on the same network.";

impl egui_pop::api::Plugin for Telling {
    fn id(&self) -> egui_pop::model::ids::PluginId {
        egui_pop::model::ids::PluginId::from_static("testing.telling")
    }

    fn connect(
        &mut self,
        ctx: &mut egui_pop::api::Ctx<'_>,
    ) -> Result<(), egui_pop::api::PluginError> {
        ctx.command(
            egui_pop::model::commands::CommandSpec::new(
                egui_pop::model::ids::CommandId::from_static(TOLD),
                "Add cloudy",
                "Testing",
            ),
            |call| {
                Err(call.fail(
                    egui_pop::api::notices::CommandError::new(TOLD_HEADLINE)
                        .reason(TOLD_REASON)
                        .hint(TOLD_HINT)
                        .details("connect 192.168.1.12:7443: No route to host"),
                ))
            },
        )
        .map_err(egui_pop::api::PluginError::Ctx)?;
        Ok(())
    }
}

/// Opens the Notices panel and the note of the row `headline`.
fn open_note(h: &mut Harness<'_, Shell>, headline: &str) {
    let app = h.state().app().handle().clone();
    app.run(
        egui_pop::api::workbench::panel_menu::CMD_PANEL_OPEN.clone(),
        json!({ "panel": PANEL_NOTICES.as_str() }),
    );
    for _ in 0..3 {
        h.run();
    }
    assert!(app.panel_visible(&PANEL_NOTICES));
    h.query_all_by_label(headline)
        .last()
        .expect("its row in the panel")
        .click_accesskit();
    h.run();
    h.run();
}

#[test]
fn a_failure_told_by_its_handler_keeps_its_reason_and_hint() {
    let shell = Shell::builder(helios_panels(), None)
        .plugin(Telling)
        .build();
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.run();
    let error = h
        .state_mut()
        .run(TOLD, json!(null), Origin::User)
        .unwrap_err();
    assert!(error.contains(TOLD_HEADLINE), "{error}");
    h.run();
    let app = h.state().app().handle().clone();
    let raised = app
        .notices()
        .into_iter()
        .find(|k| k.notice.subject.as_deref() == Some(&format!("command:{TOLD}")))
        .expect("the failure raised as a notice")
        .notice;
    // The handler's own words, not "… did not work" and the generic hint.
    assert_eq!(raised.headline, TOLD_HEADLINE);
    assert_eq!(raised.reason.as_deref(), Some(TOLD_REASON));
    assert_eq!(raised.hint.as_deref(), Some(TOLD_HINT));
    assert!(
        raised
            .details
            .as_deref()
            .is_some_and(|d| d.contains("No route to host")),
        "{raised:?}"
    );
    // The toast says the reason and the hint.
    assert!(toasted(&h, TOLD_REASON), "the toast says why");
    assert!(toasted(&h, TOLD_HINT), "the toast says what to do");
    // So does its note in the Notices panel.
    open_note(&mut h, TOLD_HEADLINE);
    assert!(h.query_by_label(TOLD_REASON).is_some(), "the note says why");
    assert!(
        h.query_by_label(TOLD_HINT).is_some(),
        "the note says its hint"
    );
}

#[test]
fn bug_report_on_an_older_notice_opens_that_notice_s_report() {
    let mut shell = Shell::new(helios_panels(), None);
    for (id, text) in [
        ("testing.first", "the first went wrong"),
        ("testing.second", "the second went wrong"),
    ] {
        shell
            .register(CommandSpec::new(id, "Fail", "Testing"), move |_, _| {
                Err(text.to_string())
            })
            .unwrap();
    }
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.run();
    for id in ["testing.first", "testing.second"] {
        assert!(h.state_mut().run(id, json!(null), Origin::User).is_err());
        h.run();
    }
    let app = h.state().app().handle().clone();
    let first = app
        .notices()
        .into_iter()
        .find(|k| k.notice.subject.as_deref() == Some("command:testing.first"))
        .expect("the first failure raised")
        .notice;
    // Its "Bug report" names this failure, not the last one.
    let action = &first.actions[0];
    assert_eq!(action.id, "notice.details");
    assert!(action.args["failure"].is_u64(), "{action:?}");
    // Every toast away: the older failure's note in the Notices panel.
    let toasts = app.service(&egui_pop::api::toasts::TOASTS).unwrap();
    for t in toasts.shown() {
        toasts.dismiss(t.id);
    }
    h.run();
    open_note(&mut h, &first.headline);
    h.get_by_role_and_label(Role::Button, "Bug report")
        .click_accesskit();
    for _ in 0..3 {
        h.run();
    }
    let dialog = h
        .state_mut()
        .run("dialog.current", json!(null), Origin::User)
        .unwrap()
        .to_string();
    assert!(dialog.contains("the first went wrong"), "{dialog}");
    assert!(
        dialog.contains(r#"["command","testing.first"]"#),
        "{dialog}"
    );
    assert!(!dialog.contains("the second went wrong"), "{dialog}");
}

fn shell_in(dir: &Path) -> Harness<'static, Shell> {
    let shell = Shell::builder(helios_panels(), Some(dir.join("ui"))).build();
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.run();
    h
}

#[test]
fn an_unseen_error_outlives_a_restart() {
    let dir = temp("restart");
    let mut h = shell_in(&dir);
    background_import_fails(&mut h);
    assert_eq!(h.state().app().handle().notice_badge().errors, 1);
    h.state().app().save().unwrap();
    assert!(dir.join("ui").join("notices.json").exists());
    drop(h);
    let h = shell_in(&dir);
    let app = h.state().app().handle().clone();
    assert_eq!(app.notice_badge().errors, 1, "the bell still rings");
    assert!(
        app.notices()
            .iter()
            .any(|k| !k.seen && k.notice.headline.contains(FAILURE))
    );
    drop(h);
    let _ = std::fs::remove_dir_all(&dir);
}
