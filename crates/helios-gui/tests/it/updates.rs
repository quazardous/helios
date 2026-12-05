//! The update check on the desktop, against a local stub of GitHub's
//! `releases/latest` serving a fixture: a newer release shows the status
//! bar's symbol and one Decisions entry, and the Updates page the command
//! to copy; offline, nothing shows and the page says it could not check;
//! with the setting off, no request is made until Help › Check for
//! updates… asks one. The request says `User-Agent: Helios` and nothing
//! else of this machine.

use std::io::{BufRead as _, BufReader, Write as _};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use egui_pop::core::indicator;
use helios_gui::shell::{UPDATE_BADGE, UPDATE_COMMAND};
use helios_gui::updates::Config;
use helios_gui::{Shell, headless, helios_panels};
use helios_shell::commands::Origin;
use serde_json::json;

const LATEST: &str = include_str!("../../../helios-update/fixtures/latest.json");

/// A stub of GitHub's API: each request's head kept, answered with the
/// fixture.
struct Stub {
    base: String,
    heads: Arc<Mutex<Vec<String>>>,
}

impl Stub {
    fn start() -> Stub {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let heads = Arc::new(Mutex::new(Vec::new()));
        let kept = heads.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut head = String::new();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    head.push_str(&line);
                }
                kept.lock().unwrap().push(head);
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: \"fixture\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{LATEST}",
                    LATEST.len()
                );
            }
        });
        Stub { base, heads }
    }

    fn requests(&self) -> usize {
        self.heads.lock().unwrap().len()
    }
}

/// An address nothing listens on: connection refused, as offline.
fn nowhere() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    base
}

/// A desktop running 0.99.0 from the .rpm, asking `base`.
fn shell(base: &str) -> Shell {
    let mut shell = Shell::new(helios_panels(), None);
    shell.set_updates(Config {
        base_url: base.to_owned(),
        running: semver::Version::new(0, 99, 0),
        package: helios_update::Package::System {
            format: helios_update::Format::Rpm,
            package: helios_update::SystemPackage::Desktop,
        },
        arch: "x86_64".into(),
        cache: None,
        first_after: Duration::ZERO,
    });
    shell
}

/// The `updates.check` setting set to `value`.
fn set_frequency(h: &Harness<'_, Shell>, value: &str) {
    use egui_pop::model::values::{Change, Set, Value as PopValue};
    let store = h.state().app().handle().store();
    store
        .lock()
        .unwrap()
        .set(
            Set::new(
                &format!("settings/{}", helios_gui::updates::SETTING),
                Change::To(PopValue::Choice(value.into())),
                egui_pop::model::commands::Origin::User,
            )
            .untracked(),
        )
        .unwrap();
}

fn badge(h: &Harness<'_, Shell>) -> Option<indicator::Record> {
    indicator::find(&h.ctx, UPDATE_BADGE).filter(|r| r.shown)
}

/// The Decisions entries about an update, by headline.
fn asks(h: &Harness<'_, Shell>) -> Vec<String> {
    helios_gui::notices::asks(h.state().app().handle())
        .into_iter()
        .filter(|k| {
            k.notice
                .subject
                .as_deref()
                .is_some_and(|s| s.starts_with("update:"))
        })
        .map(|k| k.notice.headline)
        .collect()
}

/// Steps frames until `done` holds, for ten seconds at most.
fn until(h: &mut Harness<'_, Shell>, what: &str, done: impl Fn(&Harness<'_, Shell>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        h.step();
        if done(h) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("never got there: {what}");
}

#[test]
fn a_newer_release_shows_the_symbol_one_decision_and_the_command() {
    let stub = Stub::start();
    let mut h = headless::harness(shell(&stub.base), vec2(1280.0, 800.0));
    h.step();
    set_frequency(&h, "daily");
    until(&mut h, "the symbol", |h| badge(h).is_some());
    let b = badge(&h).unwrap();
    let name = b.name.unwrap_or_default();
    assert!(
        name.contains("0.99.2") && name.contains("0.99.0"),
        "the reason in its name: {name}"
    );
    until(&mut h, "the Decisions entry", |h| !asks(h).is_empty());
    assert_eq!(asks(&h), ["Update to 0.99.2"]);
    // One request, naming nothing of this machine.
    assert_eq!(stub.requests(), 1);
    let head = stub.heads.lock().unwrap()[0].to_ascii_lowercase();
    assert!(head.starts_with("get /repos/quazardous/helios/releases/latest "));
    assert!(head.contains("\r\nuser-agent: helios\r\n"), "{head}");
    // Nothing more while the answer is fresh.
    for _ in 0..20 {
        h.step();
    }
    assert_eq!(stub.requests(), 1, "daily: once");
    assert_eq!(asks(&h).len(), 1, "raised once");

    // The entry's action opens the page without asking again: the
    // command to copy, never run.
    h.state_mut()
        .run(UPDATE_COMMAND, json!({ "check": false }), Origin::User)
        .unwrap();
    until(&mut h, "the page", |h| h.state().updates_page_open());
    until(&mut h, "the command", |h| {
        h.query_by_label_contains("sudo dnf install https://")
            .is_some()
    });
    until(&mut h, "the state", |h| {
        h.query_by_label_contains("Helios 0.99.2 is out").is_some()
    });
    assert!(
        h.query_by_label_contains("backups resume").is_some(),
        "what's new"
    );
    assert_eq!(stub.requests(), 1);
}

#[test]
fn offline_shows_nothing_and_the_page_says_it_could_not_check() {
    let mut h = headless::harness(shell(&nowhere()), vec2(1280.0, 800.0));
    h.step();
    set_frequency(&h, "daily");
    until(&mut h, "a check that failed", |h| {
        let s = h.state().update_state();
        s.runs >= 1 && s.error.is_some()
    });
    for _ in 0..5 {
        h.step();
    }
    assert!(badge(&h).is_none(), "no symbol");
    assert!(asks(&h).is_empty(), "no Decisions entry");
    // Backed off: no second automatic try at once.
    assert_eq!(h.state().update_state().runs, 1);

    h.state_mut()
        .run(UPDATE_COMMAND, json!({}), Origin::User)
        .unwrap();
    until(&mut h, "the page", |h| h.state().updates_page_open());
    // The page's status note, by role: a note is also announced, so the
    // live region (a `Status` node) holds the same words once it is read.
    let labels = |h: &Harness<'_, Shell>| {
        h.query_all_by_label_contains("Could not check")
            .filter(|n| n.accesskit_node().role() == egui::accesskit::Role::Label)
            .count()
    };
    until(&mut h, "could not check", |h| labels(h) > 0);
    assert_eq!(labels(&h), 1, "one control says it");
    assert!(badge(&h).is_none());
}

#[test]
fn with_the_setting_off_only_help_check_for_updates_asks() {
    let stub = Stub::start();
    let mut h = headless::harness(shell(&stub.base), vec2(1280.0, 800.0));
    // Off by default: frames go by, nothing is asked.
    let quiet = Instant::now() + Duration::from_millis(800);
    while Instant::now() < quiet {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(stub.requests(), 0, "no automatic request");
    assert_eq!(h.state().update_state().runs, 0);

    // Help › Check for updates… asks at once and opens the page.
    h.state_mut()
        .run(UPDATE_COMMAND, json!({}), Origin::User)
        .unwrap();
    until(&mut h, "the request", |_| stub.requests() == 1);
    until(&mut h, "the page", |h| h.state().updates_page_open());
    until(&mut h, "the answer", |h| {
        h.query_by_label_contains("Helios 0.99.2 is out").is_some()
    });
    until(&mut h, "the symbol", |h| badge(h).is_some());
    assert_eq!(stub.requests(), 1);
}
