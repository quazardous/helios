//! Import accounts: "Add…" in the import window's Sources
//! column offers the connectors that declare a connection process, runs
//! their steps in the window's dialog (here a fake connector's form and
//! test), and the account appears in the column with its state;
//! Settings > Accounts lists it with Reconnect and Sign out. An agent may
//! fill a form, never a secret. Settings > Accounts also sets the
//! person's own OAuth client of a connector signing in through OAuth.
//! An account is shown with its address once its sign-in read it; one
//! signed in before its connector asked who it is offers a reconnection;
//! the Google Photos-like source's screen shows the account once (one
//! row under Services, one header line with its menu) and one primary
//! action per state: choose photos, the wait for the service's page as a
//! status line with Cancel, and for each error one sentence and one
//! action; it never asks for a folder: the photos go to the source's
//! `download` folder, shown pre-filled in its Parameters. The photos
//! chosen fill the ordinary grid in the middle ("in your Library"
//! marked, "Choose more…" in the Detail column adding a new page's), and
//! the footer's Import imports them as a card's.
//! Settings > Accounts manages them: the sources using each, its last
//! use and status (a refused token says so), rename, reconnect, and
//! disconnect asking what to do with the sources; never a token shown.

use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use helios_connect::ConnectorProvider as _;
use helios_connect::account::{
    AccountBook, AccountState, MemoryAccounts, MemorySecrets, Secrets as _,
};
use helios_connect::fake::{FakeProvider, ID};
use helios_gui::{Shell, headless, helios_panels};
use helios_shell::commands::Origin;
use serde_json::{Value, json};

use crate::shot::Shots as _;

fn until(h: &mut Harness<'_, Shell>, what: &str, done: impl Fn(&mut Harness<'_, Shell>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        h.step();
        if done(h) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    // What was shown instead, for the log.
    let labels: Vec<String> = h
        .query_all_by_label_contains("")
        .filter_map(|n| n.accesskit_node().label())
        .collect();
    panic!("never got there: {what}; shown: {labels:?}");
}

/// Whether a node with this label is shown, once or more.
fn shown(h: &Harness<'_, Shell>, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some() || said_in_lines(h, label) > 0
}

/// How many Sources items' lines (their accessible descriptions, parts
/// joined by " · ") say `part`.
fn said_in_lines(h: &Harness<'_, Shell>, part: &str) -> usize {
    h.query_all(egui_kittest::kittest::by().predicate(|n| {
        n.description().is_some_and(|d| {
            // A state mark (● ○) leads the line.
            let d = d.trim_start_matches(['●', '○']).trim_start();
            d.split(" · ").any(|p| p == part)
        })
    }))
    .count()
}

fn run(h: &mut Harness<'_, Shell>, id: &str, args: Value, origin: Origin) -> Result<Value, String> {
    let r = h.state_mut().run(id, args, origin);
    h.run_steps(2);
    r
}

fn connection(h: &mut Harness<'_, Shell>) -> Value {
    h.state_mut()
        .run("import.connection", Value::Null, Origin::User)
        .unwrap()
}

struct World {
    book: Arc<MemoryAccounts>,
    secrets: Arc<MemorySecrets>,
}

fn world() -> (World, Harness<'static, Shell>) {
    let book = Arc::new(MemoryAccounts::default());
    let secrets = Arc::new(MemorySecrets::default());
    let mut shell = Shell::new(helios_panels(), None);
    shell.add_import_connector(Arc::new(FakeProvider));
    shell.set_import_accounts(book.clone(), secrets.clone());
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.run();
    (World { book, secrets }, h)
}

#[test]
fn add_a_source_runs_the_connectors_form_and_test_and_lists_the_account_connected() {
    let (world, mut h) = world();
    run(&mut h, "library.importWindow", Value::Null, Origin::User).unwrap();
    until(&mut h, "Add…", |h| shown(h, "Add…"));
    h.get_by_label("Add…").click();
    until(&mut h, "the connectors offered", |h| {
        shown(h, "Test server")
    });
    h.get_by_label("Test server").click();
    h.run_steps(2);
    h.get_by_label("Next").click();
    until(&mut h, "the account step", |h| {
        shown(h, "Sign in to an account…")
    });
    h.get_by_label("Sign in to an account…").click();
    until(&mut h, "the form", |h| connection(h)["state"] == "form");
    let form = connection(&mut h);
    let fields: Vec<&str> = form["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["id"].as_str().unwrap())
        .collect();
    assert_eq!(fields, ["host", "user", "password"], "{form}");
    assert_eq!(form["fields"][2]["secret"], true);
    // The dialog shows the form's fields, and the account is listed as
    // connecting meanwhile.
    until(&mut h, "the dialog's form", |h| {
        shown(h, "Server") && shown(h, "Connect Test server") && shown(h, "connecting…")
    });

    // An agent fills the form but may not give the password.
    let refused = run(
        &mut h,
        "import.connectionAnswer",
        json!({ "values": { "host": "nas.local", "password": "right" } }),
        Origin::Agent("helper".into()),
    )
    .unwrap_err();
    assert!(refused.contains("never given by an agent"), "{refused}");

    run(
        &mut h,
        "import.connectionAnswer",
        json!({ "values": { "host": "nas.local", "user": "ann", "password": "right" } }),
        Origin::User,
    )
    .unwrap();
    until(&mut h, "connected", |h| {
        connection(h)["state"] == "connected"
    });
    // Connected: its name alone, no word beside it.
    until(&mut h, "the account in the Sources column", |h| {
        shown(h, "ann@nas.local") && !shown(h, "connecting…")
    });
    let accounts = world.book.accounts().unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].state, AccountState::Connected);
    assert_eq!(
        world
            .secrets
            .get(&accounts[0].id, "password")
            .unwrap()
            .as_deref(),
        Some("right")
    );
    h.get_by_label("Close").click();
    until(&mut h, "the dialog closed", |h| connection(h).is_null());
}

#[test]
fn settings_accounts_lists_the_accounts_and_signs_out_and_reconnects() {
    let (world, mut h) = world();
    let mut account = helios_connect::account::Account::new(ID, "Test server", &[]);
    account.label = "ann@nas.local".into();
    account.facts.insert("host".into(), "nas.local".into());
    account.secrets.push("password".into());
    account.state = AccountState::Connected;
    world.book.save(&account).unwrap();
    world.secrets.set(&account.id, "password", "right").unwrap();

    let rows = run(&mut h, "import.accounts", Value::Null, Origin::User).unwrap();
    let row = &rows["accounts"][0];
    assert_eq!(row["label"], "ann@nas.local", "{rows}");
    assert_eq!(row["connectorText"], "Test server");
    assert_eq!(row["stateText"], "connected");
    assert_eq!(row["tone"], "success");

    // The Settings app's Accounts scope shows the table.
    run(
        &mut h,
        "admin.open",
        json!({ "path": "accounts/list" }),
        Origin::User,
    )
    .unwrap();
    until(&mut h, "the accounts table", |h| shown(h, "ann@nas.local"));

    run(
        &mut h,
        "import.signOut",
        json!({ "account": account.id }),
        Origin::User,
    )
    .unwrap();
    assert_eq!(world.secrets.get(&account.id, "password").unwrap(), None);
    assert_eq!(
        world.book.accounts().unwrap()[0].state,
        AccountState::NotConnected
    );

    // Reconnect replays the whole process of a signed-out account: its
    // form first, in the import window.
    run(
        &mut h,
        "import.reconnect",
        json!({ "account": account.id }),
        Origin::User,
    )
    .unwrap();
    until(&mut h, "the form again", |h| {
        connection(h)["state"] == "form"
    });
    assert!(h.state().import_window_open());
    run(
        &mut h,
        "import.connectionAnswer",
        json!({ "values": { "host": "nas.local", "password": "wrong" } }),
        Origin::User,
    )
    .unwrap();
    until(&mut h, "refused", |h| connection(h)["state"] == "failed");
    assert_eq!(connection(&mut h)["why"], "the source refused the sign-in");
    until(&mut h, "needs reconnecting in the Sources column", |h| {
        shown(h, "needs reconnecting")
    });
    assert!(matches!(
        world.book.accounts().unwrap()[0].state,
        AccountState::NeedsAttention { .. }
    ));
}

/// An account's source selected in the Sources column: the Choices column
/// shows its choices, without those its connector cannot honour (a
/// remote one always copies, and has no darktable sidecars); a folder
/// ticked shows them again.
#[test]
fn the_profile_follows_the_selected_source_and_a_remote_one_always_copies() {
    let (world, mut h) = world();
    let mut account = helios_connect::account::Account::new(ID, "ann@nas.local", &[]);
    account.state = AccountState::Connected;
    world.book.save(&account).unwrap();
    let kept = std::rc::Rc::new(std::cell::RefCell::new(None::<String>));
    let (read, write) = (kept.clone(), kept.clone());
    h.state_mut().keep_import_sources_with(
        Box::new(move || Ok(read.borrow().clone())),
        Box::new(move |text| {
            *write.borrow_mut() = Some(text.to_string());
            Ok(())
        }),
    );
    let folder =
        std::env::temp_dir().join(format!("helios-gui-accounts-src-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    run(
        &mut h,
        "library.importWindow",
        json!({ "source": folder }),
        Origin::User,
    )
    .unwrap();
    until(&mut h, "the account listed", |h| shown(h, "ann@nas.local"));
    h.get_by_label("ann@nas.local").click();
    until(&mut h, "the account's choices", |h| {
        shown(h, "ann@nas.local: the default choices")
    });
    // A remote source always copies, whatever the profile says.
    assert!(h.state().import_copies());
    let _ = h.get_by_label_contains("Copied into Library/");
    // A profile picked is the account's own.
    let keep_all = h
        .state_mut()
        .put_import_profile(helios_gui::shell::ImportProfile {
            id: String::new(),
            name: "Keep all".into(),
            choices: helios_gui::shell::Choices {
                duplicates: helios_library::import::Duplicates::Keep,
                ..helios_gui::shell::Choices::default()
            },
        });
    assert!(h.state_mut().use_import_profile(&keep_all));
    until(&mut h, "the account's own choices", |h| {
        shown(h, "ann@nas.local: its own choices")
    });
    let text = kept.borrow().clone().unwrap_or_default();
    assert!(
        text.contains(&account.id) && text.contains("keep"),
        "{text}"
    );
    // A folder ticked: its choices, every one of them.
    run(
        &mut h,
        "library.importWindow",
        json!({ "source": folder }),
        Origin::User,
    )
    .unwrap();
    until(&mut h, "the folder's choices", |h| {
        h.state().import_choices().duplicates.as_str() == "skip"
    });
    assert_eq!(h.state().import_profile_in_use(), "everyday");
    let _ = std::fs::remove_dir_all(&folder);
}

/// The fake connector declaring the names its copies can take: a file's
/// name, its date and a number, no camera.
struct NamingFake;

impl helios_connect::ConnectorProvider for NamingFake {
    fn manifest(&self) -> helios_connect::ConnectorManifest {
        let mut m = FakeProvider.manifest();
        let mut setup = m.setup().unwrap();
        setup.naming = vec!["stem".into(), "date".into(), "seq".into()];
        m.setup = Some(setup);
        m
    }

    fn create(
        &self,
        settings: &helios_connect::Settings,
        services: &helios_connect::ConnectorServices,
    ) -> Result<Box<dyn helios_connect::Connector>, helios_connect::ConnectorError> {
        FakeProvider.create(settings, services)
    }
}

#[test]
fn the_profile_editor_offers_only_what_the_selected_sources_connector_declares() {
    let (world, mut h) = world();
    h.state_mut().add_import_connector(Arc::new(NamingFake));
    let mut account = helios_connect::account::Account::new(ID, "ann@nas.local", &[]);
    account.state = AccountState::Connected;
    world.book.save(&account).unwrap();
    let kept = std::rc::Rc::new(std::cell::RefCell::new(None::<String>));
    let (read, write) = (kept.clone(), kept.clone());
    h.state_mut().keep_import_sources_with(
        Box::new(move || Ok(read.borrow().clone())),
        Box::new(move |text| {
            *write.borrow_mut() = Some(text.to_string());
            Ok(())
        }),
    );
    let folder =
        std::env::temp_dir().join(format!("helios-gui-accounts-editor-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    run(
        &mut h,
        "library.importWindow",
        json!({ "source": folder }),
        Origin::User,
    )
    .unwrap();
    // A folder: every option, copy or add and every name.
    h.state_mut().open_import_profiles();
    until(&mut h, "the folder's editor", |h| {
        shown(h, "Add where they are")
    });
    assert!(shown(&h, "Date, time and camera"));
    h.get_by_label("Done").click();
    until(&mut h, "the editor closed", |h| {
        !h.state().import_profiles_open()
    });
    // The account: its connector always copies and names no camera.
    until(&mut h, "the account listed", |h| shown(h, "ann@nas.local"));
    h.get_by_label("ann@nas.local").click();
    until(&mut h, "the account's choices", |h| {
        shown(h, "ann@nas.local: the default choices")
    });
    h.state_mut().open_import_profiles();
    until(&mut h, "the account's editor", |h| {
        shown(h, "Date and number")
    });
    assert!(!shown(&h, "Add where they are"), "never added in place");
    assert!(!shown(&h, "Date, time and camera"), "no camera to name by");
    let _ = std::fs::remove_dir_all(&folder);
}

/// A connector signing in through OAuth: the fake's, with an `oauth`
/// step in place of its form.
struct OauthProvider;

impl helios_connect::ConnectorProvider for OauthProvider {
    fn manifest(&self) -> helios_connect::ConnectorManifest {
        let mut m = FakeProvider.manifest();
        m.id = "fake-photos".into();
        m.connect = vec![helios_connect::ConnectStep {
            id: "sign-in".into(),
            kind: helios_connect::StepKind::Oauth {
                authorize: "http://127.0.0.1:9/authorize".into(),
                token: "http://127.0.0.1:9/token".into(),
                scopes: Vec::new(),
                revoke: None,
                client_id: None,
            },
        }];
        m
    }

    fn create(
        &self,
        settings: &helios_connect::Settings,
        services: &helios_connect::ConnectorServices,
    ) -> Result<Box<dyn helios_connect::Connector>, helios_connect::ConnectorError> {
        FakeProvider.create(settings, services)
    }
}

#[test]
fn settings_accounts_sets_the_person_s_own_oauth_client_over_helios_s() {
    use helios_connect::oauth::{self, Client, OAuth};
    let book = Arc::new(MemoryAccounts::default());
    let secrets = Arc::new(MemorySecrets::default());
    let mut shell = Shell::new(helios_panels(), None);
    shell.add_import_connector(Arc::new(OauthProvider));
    shell.set_import_sign_in(Arc::new(
        OAuth::with_env(Arc::new(|_| None))
            .with_built_in(Arc::new(|_| {
                Client::of(Some("helios-id"), Some("helios-secret"))
            }))
            .with_own_in(secrets.clone()),
    ));
    shell.set_import_accounts(book, secrets.clone());
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.run();
    let row = |h: &mut Harness<'_, Shell>| {
        run(h, "import.oauthClients", Value::Null, Origin::User).unwrap()["clients"][0].clone()
    };
    let r = row(&mut h);
    assert_eq!(r["connector"], "fake-photos");
    assert_eq!(r["source"], "builtIn");
    assert_eq!(r["own"], false);
    // An agent may not give the secret; the person types it.
    let set = |id: &str, secret: &str| json!({ "connector": "fake-photos", "clientId": id, "clientSecret": secret });
    assert!(
        run(
            &mut h,
            "import.setOAuthClient",
            set("mine", "my-secret"),
            Origin::Agent("helper".into())
        )
        .is_err()
    );
    assert_eq!(oauth::own_client(secrets.as_ref(), "fake-photos"), None);
    run(
        &mut h,
        "import.setOAuthClient",
        set("mine", "my-secret"),
        Origin::User,
    )
    .unwrap();
    let r = row(&mut h);
    assert_eq!(r["source"], "own");
    assert_eq!((&r["own"], &r["clientId"]), (&json!(true), &json!("mine")));
    assert_eq!(r["clientSecret"], "", "a secret is never read back");
    assert_eq!(
        oauth::own_client(secrets.as_ref(), "fake-photos"),
        Client::of(Some("mine"), Some("my-secret"))
    );
    // "Use Helios's client" forgets it.
    run(
        &mut h,
        "import.setOAuthClient",
        json!({ "connector": "fake-photos", "own": false }),
        Origin::User,
    )
    .unwrap();
    assert_eq!(row(&mut h)["source"], "builtIn");
    assert!(
        secrets
            .get("oauth-client/fake-photos", "client_secret")
            .unwrap()
            .is_none()
    );
    // A connector without an OAuth sign-in has no client to set.
    assert!(
        run(
            &mut h,
            "import.setOAuthClient",
            json!({ "connector": ID, "clientId": "x" }),
            Origin::User
        )
        .is_err()
    );
}

/// The sources kept in memory, as the node would keep them.
fn keep_sources(h: &mut Harness<'_, Shell>) -> std::rc::Rc<std::cell::RefCell<Option<String>>> {
    let kept = std::rc::Rc::new(std::cell::RefCell::new(None::<String>));
    let (read, write) = (kept.clone(), kept.clone());
    h.state_mut().keep_import_sources_with(
        Box::new(move || Ok(read.borrow().clone())),
        Box::new(move |text| {
            *write.borrow_mut() = Some(text.to_string());
            Ok(())
        }),
    );
    kept
}

fn click(h: &mut Harness<'_, Shell>, label: &str) {
    h.query_all_by_label(label)
        .next()
        .unwrap_or_else(|| panic!("no {label}"))
        .click();
    h.run_steps(3);
}

/// The wizard taken to the account step of the fake connector, then an
/// account signed in to there: the wizard picks it.
fn wizard_signed_in(h: &mut Harness<'_, Shell>) {
    run(h, "library.importWindow", Value::Null, Origin::User).unwrap();
    until(h, "Add…", |h| shown(h, "Add…"));
    click(h, "Add…");
    // The connector's line says what it does.
    until(h, "the kinds", |h| shown(h, "A server for tests"));
    click(h, "Test server");
    click(h, "Next");
    until(h, "the account step", |h| {
        shown(h, "Sign in to an account…")
    });
    assert!(shown(h, "No account yet"));
    click(h, "Sign in to an account…");
    until(h, "the form", |h| connection(h)["state"] == "form");
    run(
        h,
        "import.connectionAnswer",
        json!({ "values": { "host": "nas.local", "user": "ann", "password": "right" } }),
        Origin::User,
    )
    .unwrap();
    until(h, "connected", |h| connection(h)["state"] == "connected");
    click(h, "Close");
    until(h, "the dialog closed", |h| connection(h).is_null());
    until(h, "the account listed in the step", |h| {
        shown(h, "ann@nas.local")
    });
}

/// "Add…" for a connector reached through an account: its setup step
/// is the account's sign-in, its "how to import" step picks a profile
/// and says its photos are always copied, the source is saved under its
/// name, pointing at its profile, and selected.
#[test]
fn the_add_wizard_signs_in_to_an_account_and_says_a_remote_source_is_copied() {
    let (world, mut h) = world();
    let kept = keep_sources(&mut h);
    let keep_all = h
        .state_mut()
        .put_import_profile(helios_gui::shell::ImportProfile {
            id: String::new(),
            name: "Keep all".into(),
            choices: helios_gui::shell::Choices {
                duplicates: helios_library::import::Duplicates::Keep,
                ..helios_gui::shell::Choices::default()
            },
        });
    wizard_signed_in(&mut h);
    click(&mut h, "Next");
    until(&mut h, "the profiles", |h| shown(h, "Everyday"));
    assert!(
        shown(
            &h,
            "This source's photos are always copied into the Library: it cannot add them where they are."
        ),
        "a remote source always copies"
    );
    click(&mut h, "Keep all");
    click(&mut h, "Next");
    // The name starts as the account's; the person makes it theirs.
    h.query_all_by_role(egui::accesskit::Role::TextInput)
        .find(egui_kittest::Node::is_focused)
        .expect("the name field focused")
        .type_text(" photos");
    h.run_steps(3);
    click(&mut h, "Add the source");
    let accounts = world.book.accounts().unwrap();
    assert_eq!(accounts.len(), 1);
    let sources = h.state().import_sources();
    assert_eq!(sources.len(), 1, "{sources:?}");
    let source = &sources[0];
    assert_eq!(source.connector, ID);
    assert_eq!(source.account.as_deref(), Some(accounts[0].id.as_str()));
    assert!(source.path.is_none());
    assert_eq!(source.profile.as_deref(), Some(keep_all.as_str()));
    let name = source.name.clone().unwrap_or_default();
    assert!(name.contains("photos"), "the name typed: {name}");
    let choices = source.choices.clone().expect("its profile's choices");
    assert_eq!(choices.duplicates.as_str(), "keep");
    assert!(
        kept.borrow()
            .as_deref()
            .unwrap_or_default()
            .contains(&accounts[0].id)
    );
    // Selected; listed under Services by its name.
    until(&mut h, "listed by its name", |h| {
        shown(h, "Services") && shown(h, &name)
    });
}

/// Cancel in the wizard leaves no source, wherever it is pressed; an
/// account signed in to on the way stays an account.
#[test]
fn cancelling_the_add_a_source_wizard_after_signing_in_keeps_the_account_only() {
    let (world, mut h) = world();
    let kept = keep_sources(&mut h);
    wizard_signed_in(&mut h);
    click(&mut h, "Cancel");
    assert!(!h.state().import_wizard_open());
    assert!(h.state().import_sources().is_empty());
    assert_eq!(world.book.accounts().unwrap().len(), 1);
    // Again, to the choices and to the name: the account is offered, picked
    // by a click.
    for steps in [1, 2] {
        click(&mut h, "Add…");
        click(&mut h, "Test server");
        click(&mut h, "Next");
        click(&mut h, "ann@nas.local");
        for _ in 0..steps {
            click(&mut h, "Next");
        }
        click(&mut h, "Cancel");
        assert!(!h.state().import_wizard_open(), "{steps}");
        assert!(h.state().import_sources().is_empty(), "{steps}");
    }
    assert_eq!(*kept.borrow(), None);
}

/// The browser openings asked, with when: an opener that returns at
/// once, as the platform's does.
#[derive(Clone, Default)]
struct Opened(Arc<std::sync::Mutex<Vec<(String, Instant)>>>);

impl Opened {
    fn opener(&self) -> Arc<dyn Fn(&str) + Send + Sync> {
        let seen = self.0.clone();
        Arc::new(move |url: &str| {
            seen.lock().unwrap().push((url.to_owned(), Instant::now()));
        })
    }

    fn urls(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .map(|(u, _)| u.clone())
            .collect()
    }

    /// Waits for the `n`th opening, without a frame of the window: the
    /// time it took from `from`.
    fn nth_after(&self, n: usize, from: Instant) -> Duration {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some((_, at)) = self.0.lock().unwrap().get(n - 1) {
                return at.saturating_duration_since(from);
            }
            assert!(Instant::now() < deadline, "the browser was never opened");
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

/// A sign-in whose consent page is opened, then waited on until
/// cancelled.
struct SlowSignIn;

impl helios_connect::connect::WebSteps for SlowSignIn {
    fn oauth(
        &self,
        _account: &mut helios_connect::account::Account,
        _step: &helios_connect::StepKind,
        _secrets: &dyn helios_connect::account::Secrets,
        browser: &dyn Fn(&str),
        cancel: &helios_connect::Cancel,
    ) -> Result<(), String> {
        browser("https://accounts.example.org/consent?state=1");
        while !cancel.is_cancelled() {
            std::thread::sleep(Duration::from_millis(5));
        }
        Err("cancelled".into())
    }
}

#[test]
fn a_sign_in_opens_the_browser_at_once_without_waiting_for_a_frame() {
    let book = Arc::new(MemoryAccounts::default());
    let secrets = Arc::new(MemorySecrets::default());
    let opened = Opened::default();
    let mut shell = Shell::new(helios_panels(), None);
    shell.add_import_connector(Arc::new(OauthProvider));
    shell.set_import_sign_in(Arc::new(SlowSignIn));
    shell.set_import_browser(opened.opener());
    shell.set_import_accounts(book, secrets);
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.run();
    run(&mut h, "library.importWindow", Value::Null, Origin::User).unwrap();
    until(&mut h, "Add…", |h| shown(h, "Add…"));
    h.get_by_label("Add…").click();
    until(&mut h, "the connectors offered", |h| {
        shown(h, "Test server")
    });
    h.get_by_label("Test server").click();
    h.run_steps(2);
    h.get_by_label("Next").click();
    until(&mut h, "the account step", |h| {
        shown(h, "Sign in to an account…")
    });
    h.get_by_label("Sign in to an account…").click();
    // The frame that takes the click starts the sign-in; the browser
    // opens from the sign-in itself, no later frame or input needed.
    let clicked = Instant::now();
    h.step();
    let took = opened.nth_after(1, clicked);
    crate::wall_clock::within("the browser opened", took, Duration::from_millis(200));
    assert_eq!(
        opened.urls(),
        ["https://accounts.example.org/consent?state=1"]
    );
    // The dialog shows the link, to copy, and opens it again on demand.
    until(&mut h, "the link and Open again", |h| {
        shown(h, "Open again") && shown(h, "Copy link")
    });
    h.run_steps(4);
    assert_eq!(opened.urls().len(), 1, "opened once per page");
    h.get_by_label("Open again").click();
    h.run_steps(2);
    assert_eq!(opened.urls().len(), 2, "and again when asked");
}

/// A connector that picks: each picking a new session (`s1`, `s2`…), the
/// first `expired` of them expiring before the person is done; `end`
/// says how the others end.
struct Picks {
    sessions: Arc<std::sync::atomic::AtomicU32>,
    expired: u32,
    end: End,
    /// How many pickings saw their cancel.
    cancelled: Arc<std::sync::atomic::AtomicU32>,
    slow: SlowPick,
}

/// A picking listed in two pages (`p1`, `p2`, then `p3`, `p4`), the
/// second held while `hold` is set; `ends` counts the pickings ended.
#[derive(Clone, Default)]
struct SlowPick {
    hold: Option<Arc<std::sync::atomic::AtomicBool>>,
    ends: Arc<std::sync::atomic::AtomicU32>,
}

/// How the fake service's page ends.
#[derive(Clone, Copy)]
enum End {
    /// The person is still choosing, until the deadline or Cancel.
    Wait,
    /// Done at once.
    Done,
    /// Left without Done: nothing chosen.
    Nothing,
    /// The service refuses the account's sign-in.
    Refused,
    /// The first page refuses the account's sign-in (its access lapsed
    /// since an earlier run); the next ones are done at once.
    RefusedOnce,
    /// The service cannot be reached.
    Down,
}

const PICKS: &str = "fake-picks";

/// [`Picks`]' download folder pattern.
const DOWNLOAD: &str = "/photos/{account}";

impl helios_connect::ConnectorProvider for Picks {
    fn manifest(&self) -> helios_connect::ConnectorManifest {
        let mut m = FakeProvider.manifest();
        m.id = PICKS.into();
        m.caps.picks = true;
        // As Google Photos declares: its own picking page alone.
        m.browsers = vec![helios_connect::Browser::Picker];
        m
    }

    /// As Google Photos declares: the folder its photos are downloaded
    /// into, the account's in its default.
    fn config(&self) -> helios_core::config::Contracts {
        use helios_core::config::{ConfigKey, Contract, KeyType, PathKind};
        helios_core::config::Contracts {
            source: Contract::new().key(
                "download",
                ConfigKey::new(KeyType::Path)
                    .path(PathKind::Folder)
                    .default_value(json!(DOWNLOAD))
                    .label("Download into"),
            ),
            ..Default::default()
        }
    }

    fn create(
        &self,
        _settings: &helios_connect::Settings,
        _services: &helios_connect::ConnectorServices,
    ) -> Result<Box<dyn helios_connect::Connector>, helios_connect::ConnectorError> {
        Ok(Box::new(PickConnector {
            sessions: self.sessions.clone(),
            expired: self.expired,
            end: self.end,
            current: std::sync::Mutex::new(0),
            cancelled: self.cancelled.clone(),
            slow: self.slow.clone(),
        }))
    }
}

struct PickConnector {
    sessions: Arc<std::sync::atomic::AtomicU32>,
    expired: u32,
    end: End,
    current: std::sync::Mutex<u32>,
    cancelled: Arc<std::sync::atomic::AtomicU32>,
    slow: SlowPick,
}

impl helios_connect::Connector for PickConnector {
    fn describe(&self) -> helios_connect::ConnectorInfo {
        helios_connect::ConnectorInfo {
            id: PICKS.into(),
            label: FakeProvider.manifest().label,
            caps: Picks {
                sessions: Arc::default(),
                expired: 0,
                end: End::Wait,
                cancelled: Arc::default(),
                slow: SlowPick::default(),
            }
            .manifest()
            .caps,
        }
    }

    fn sources(
        &self,
        _account: Option<&helios_connect::AccountRef>,
    ) -> Result<Vec<helios_connect::SourceRef>, helios_connect::ConnectorError> {
        Ok(Vec::new())
    }

    /// What the page chose: `p1` and `p2` the first time, `p2` again and
    /// `p3` the next.
    fn list(
        &self,
        _source: &helios_connect::SourceRef,
        from: Option<&helios_connect::Cursor>,
        _page: usize,
        cancel: &helios_connect::Cancel,
    ) -> Result<helios_connect::Page, helios_connect::ConnectorError> {
        if let Some(hold) = &self.slow.hold {
            if from.is_none() {
                return Ok(helios_connect::Page {
                    items: ["p1", "p2"].iter().map(|id| chosen_item(id)).collect(),
                    next: Some(helios_connect::Cursor("2".into())),
                    complete: false,
                });
            }
            while hold.load(std::sync::atomic::Ordering::SeqCst) {
                if cancel.is_cancelled() {
                    return Err(helios_connect::ConnectorError::Cancelled);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            return Ok(helios_connect::Page {
                items: ["p3", "p4"].iter().map(|id| chosen_item(id)).collect(),
                next: None,
                complete: true,
            });
        }
        let ids: &[&str] = if *self.current.lock().unwrap() <= 1 {
            &["p1", "p2"]
        } else {
            &["p2", "p3"]
        };
        Ok(helios_connect::Page {
            items: ids.iter().map(|id| chosen_item(id)).collect(),
            complete: true,
            ..helios_connect::Page::default()
        })
    }

    /// A reconnection's test step: the account the page is signed in to.
    fn probe(
        &self,
        _account: Option<&helios_connect::AccountRef>,
        _cancel: &helios_connect::Cancel,
    ) -> Result<helios_connect::Probed, helios_connect::ConnectorError> {
        Ok(helios_connect::Probed {
            label: Some("ann@example.org".into()),
        })
    }

    fn pick(
        &self,
        account: &helios_connect::AccountRef,
        _cancel: &helios_connect::Cancel,
    ) -> Result<helios_connect::Pick, helios_connect::ConnectorError> {
        let n = self
            .sessions
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
        *self.current.lock().unwrap() = n;
        Ok(helios_connect::Pick {
            url: format!("https://picker.example.org/pick/s{n}"),
            source: helios_connect::SourceRef {
                connector: PICKS.into(),
                id: account.id.clone(),
                label: "Picked".into(),
                root: None,
                capacity: None,
                camera: None,
            },
        })
    }

    fn picked(
        &self,
        deadline: Instant,
        cancel: &helios_connect::Cancel,
    ) -> Result<bool, helios_connect::ConnectorError> {
        if *self.current.lock().unwrap() <= self.expired {
            std::thread::sleep(Duration::from_millis(20));
            return Err(helios_connect::ConnectorError::Expired);
        }
        match self.end {
            End::Wait => {}
            End::RefusedOnce if *self.current.lock().unwrap() <= 1 => {
                return Err(helios_connect::ConnectorError::AuthNeeded);
            }
            End::Done | End::RefusedOnce => return Ok(true),
            End::Nothing => return Ok(false),
            End::Refused => return Err(helios_connect::ConnectorError::AuthNeeded),
            End::Down => return Err(helios_connect::ConnectorError::Offline),
        }
        while Instant::now() < deadline {
            if cancel.is_cancelled() {
                self.cancelled
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                return Err(helios_connect::ConnectorError::Cancelled);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(false)
    }

    fn end_pick(&self) -> Result<(), helios_connect::ConnectorError> {
        self.slow
            .ends
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }

    fn access(&self, _item: &helios_connect::ItemRef) -> helios_connect::Access {
        helios_connect::Access::Fetch
    }

    fn fetch(
        &self,
        _item: &helios_connect::ItemRef,
        _offset: u64,
        _sink: &mut dyn helios_connect::FetchSink,
        _cancel: &helios_connect::Cancel,
    ) -> Result<helios_connect::Fetched, helios_connect::ConnectorError> {
        Err(helios_connect::ConnectorError::NotFound)
    }
}

#[test]
fn a_picking_opens_its_page_at_once_and_an_expired_session_is_replaced() {
    let book = Arc::new(MemoryAccounts::default());
    let secrets = Arc::new(MemorySecrets::default());
    let mut account = helios_connect::account::Account::new(PICKS, "ann@example.org", &[]);
    account.state = AccountState::Connected;
    book.save(&account).unwrap();
    let sessions = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let opened = Opened::default();
    let mut shell = Shell::new(helios_panels(), None);
    shell.add_import_connector(Arc::new(Picks {
        sessions: sessions.clone(),
        expired: 1,
        end: End::Wait,
        cancelled: Arc::default(),
        slow: SlowPick::default(),
    }));
    shell.set_import_browser(opened.opener());
    shell.set_import_remote(Arc::new(
        |_: helios_gui::shell::RemoteImport, _: &mut dyn FnMut(&Value)| {
            Ok(helios_library::import::Report::default())
        },
    ));
    shell.set_import_accounts(book, secrets);
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.run();
    run(&mut h, "library.importWindow", Value::Null, Origin::User).unwrap();
    until(&mut h, "the account listed", |h| {
        shown(h, "ann@example.org")
    });
    click(&mut h, "ann@example.org");
    until(&mut h, CHOOSE, |h| shown(h, CHOOSE));
    h.get_by_label(CHOOSE).click();
    let clicked = Instant::now();
    h.step();
    let took = opened.nth_after(1, clicked);
    crate::wall_clock::within("the browser opened", took, Duration::from_millis(200));
    assert_eq!(opened.urls(), ["https://picker.example.org/pick/s1"]);
    // The first page runs out: said so, not waited out, and a new page
    // replaces it.
    until(&mut h, "the page said closed", |h| {
        shown(
            h,
            "The Test server page has closed. Open it again to choose your photos.",
        )
    });
    h.run_steps(4);
    h.get_by_label(CHOOSE).click();
    until(&mut h, "the new session's page opened", |_| {
        opened.urls().len() == 2
    });
    assert_eq!(
        opened.urls(),
        [
            "https://picker.example.org/pick/s1",
            "https://picker.example.org/pick/s2"
        ]
    );
    assert_eq!(sessions.load(std::sync::atomic::Ordering::SeqCst), 2);
    // The status line names the account the browser must be signed in
    // to, and the page opens again on demand.
    until(&mut h, "the account named", |h| {
        h.query_all_by_label_contains("signed in to: ann@example.org")
            .next()
            .is_some()
    });
    click(&mut h, "Open it again");
    assert_eq!(opened.urls().len(), 3, "opened again when asked");
}

/// An item the fake page chose: `IMG_<n>.JPG`, taken on 2026-10-30.
fn chosen_item(id: &str) -> helios_connect::Item {
    helios_connect::Item {
        id: helios_connect::ItemId(id.into()),
        path: format!("IMG_000{}.JPG", &id[1..]),
        size: Some(1000),
        modified: None,
        taken: Some(1_793_350_800),
        kind: helios_connect::ItemKind::Photo,
        mime: Some("image/jpeg".into()),
        metadata: std::collections::BTreeMap::new(),
        claim: None,
        revision: None,
        group: None,
    }
}

/// The primary button of a connected account of [`Picks`] (its manifest
/// says "Test server").
const CHOOSE: &str = "Choose photos in Test server…";

/// "Edit source…" on an account's source: its connector's own parameter
/// (the fake's `share`) set and kept; add where they are never offered,
/// and refused when an older document held it.
#[test]
fn edit_source_sets_an_account_sources_parameter_and_refuses_add_where_they_are() {
    use egui_kittest::kittest::By;
    let (world, mut h) = world();
    let kept = keep_sources(&mut h);
    wizard_signed_in(&mut h);
    // The connector's own parameter, at its default, under the account.
    let share = |value: &'static str| {
        By::new()
            .role(egui::accesskit::Role::TextInput)
            .value(value)
    };
    assert!(h.query(share("photos")).is_some(), "the share's field");
    // The account's own settings, from its connector's contract: kept on
    // the account, its secret in the keyring alone.
    until(&mut h, "the account's settings", |h| {
        shown(h, "Account settings")
    });
    h.get(share("eu")).focus();
    h.run_steps(2);
    h.get(share("eu")).type_text("-west");
    h.run_steps(3);
    h.get_by_label("API key").focus();
    h.run_steps(2);
    h.get_by_label("API key").type_text("hunter2-secret");
    h.run_steps(3);
    click(&mut h, "Next");
    click(&mut h, "Next");
    click(&mut h, "Add the source");
    let sources = h.state().import_sources();
    assert_eq!(sources[0].params["share"], json!("photos"));
    let account = world.book.accounts().unwrap().remove(0);
    assert_eq!(account.facts["region"], json!("eu-west"));
    assert_eq!(
        world
            .secrets
            .get(&account.id, "api-key")
            .unwrap()
            .as_deref(),
        Some("hunter2-secret")
    );
    assert!(
        !account.to_document().to_string().contains("hunter2"),
        "the secret is never in the account's document"
    );
    let name = sources[0].name.clone().unwrap_or_default();
    // A document saying add where they are (an older Helios's, say,
    // from before import profiles: its choices, no profile).
    let text = kept
        .borrow()
        .clone()
        .unwrap_or_default()
        .replace("copy_folders = true", "copy_folders = false")
        .lines()
        .filter(|l| !l.trim_start().starts_with("profile = "))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("copy_folders = false"), "{text}");
    *kept.borrow_mut() = Some(text);
    let (read, write) = (kept.clone(), kept.clone());
    h.state_mut().keep_import_sources_with(
        Box::new(move || Ok(read.borrow().clone())),
        Box::new(move |text| {
            *write.borrow_mut() = Some(text.to_string());
            Ok(())
        }),
    );
    h.run_steps(3);
    assert!(
        !h.state().import_sources()[0]
            .choices
            .as_ref()
            .unwrap()
            .copy_folders
    );
    // Edited: its share changed, copy kept as the only way.
    h.query_all_by_label(&name)
        .next()
        .expect("its row")
        .click_secondary();
    h.run_steps(3);
    click(&mut h, "Edit source…");
    until(&mut h, "the editor", |h| shown(h, "Edit source"));
    h.get(share("photos")).focus();
    h.run_steps(2);
    h.get(share("photos")).type_text("-2026");
    h.run_steps(3);
    click(&mut h, "Next");
    until(&mut h, "the profiles", |h| shown(h, "Everyday"));
    assert!(!shown(&h, "Add where they are"), "copy only");
    assert!(
        shown(
            &h,
            "This source's photos are always copied into the Library: it cannot add them where they are."
        ),
        "copy only, said"
    );
    click(&mut h, "Next");
    click(&mut h, "Save the source");
    assert!(!h.state().import_wizard_open());
    let sources = h.state().import_sources();
    assert_eq!(sources.len(), 1, "{sources:?}");
    let share = sources[0].params["share"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(share.contains("2026") && share != "photos", "{share}");
    // Its profile, Everyday; the copy its connector requires is the
    // import's (`ImportWindow::copies`), whatever the profile says.
    assert_eq!(sources[0].profile.as_deref(), Some("everyday"));
    let text = kept.borrow().clone().unwrap_or_default();
    assert!(text.contains("share = ") && text.contains("2026"), "{text}");
}

/// The library folder as a vault keeps it, in memory.
#[derive(Default)]
struct Folder(std::sync::Mutex<Option<std::path::PathBuf>>);

impl helios_gui::shell::LibraryFolder for Folder {
    fn get(&self) -> Result<Option<std::path::PathBuf>, String> {
        Ok(self.0.lock().unwrap().clone())
    }

    fn set(&self, dir: &std::path::Path) -> Result<(), String> {
        *self.0.lock().unwrap() = Some(dir.to_path_buf());
        Ok(())
    }
}

/// What each import of the chosen photos took: its Into, and the items'
/// ids.
type Imported = Arc<std::sync::Mutex<Vec<(Option<String>, Vec<String>)>>>;

/// A window with a connected account of a connector whose page is done
/// at once, the library folder and the imports the test's; the account
/// selected, its primary button shown.
fn picking_world(
    sources: Option<String>,
) -> (
    Harness<'static, Shell>,
    Opened,
    Arc<Folder>,
    Imported,
    Arc<std::sync::atomic::AtomicU32>,
) {
    let world = picking_world_with(sources, End::Done, AccountState::Connected);
    let (mut h, rest) = (world.0, (world.1, world.2, world.3, world.4));
    until(&mut h, CHOOSE, |h| shown(h, CHOOSE));
    (h, rest.0, rest.1, rest.2, rest.3)
}

/// [`picking_world`] with the service's page ending as `end`, the
/// account in `state`; the account selected.
fn picking_world_with(
    sources: Option<String>,
    end: End,
    state: AccountState,
) -> (
    Harness<'static, Shell>,
    Opened,
    Arc<Folder>,
    Imported,
    Arc<std::sync::atomic::AtomicU32>,
) {
    let w = picking_world_whole(sources, end, state);
    (w.h, w.opened, w.folder, w.imported, w.sessions)
}

/// What [`picking_world_whole`] made: the window, and what the test
/// reads of its fakes.
struct PickingWorld {
    h: Harness<'static, Shell>,
    opened: Opened,
    folder: Arc<Folder>,
    imported: Imported,
    sessions: Arc<std::sync::atomic::AtomicU32>,
    /// How many pickings saw their cancel.
    cancelled: Arc<std::sync::atomic::AtomicU32>,
    book: Arc<MemoryAccounts>,
    secrets: Arc<MemorySecrets>,
    /// The account's id; its token is in `secrets`.
    account: String,
}

/// The token the account of [`picking_world_whole`] is signed in with.
const PICK_TOKEN: &str = "tok-picks-fake";

/// [`picking_world_with`], with the fakes' handles: the account signed
/// in with [`PICK_TOKEN`] in the keyring.
fn picking_world_whole(sources: Option<String>, end: End, state: AccountState) -> PickingWorld {
    picking_world_slow(sources, end, state, SlowPick::default())
}

/// [`picking_world_whole`] with the picking listed as `slow` says.
fn picking_world_slow(
    sources: Option<String>,
    end: End,
    state: AccountState,
    slow: SlowPick,
) -> PickingWorld {
    let book = Arc::new(MemoryAccounts::default());
    let secrets = Arc::new(MemorySecrets::default());
    let mut account = helios_connect::account::Account::new(PICKS, "ann@example.org", &[]);
    account.state = state;
    account.secrets.push("refresh_token".into());
    book.save(&account).unwrap();
    secrets
        .set(&account.id, "refresh_token", PICK_TOKEN)
        .unwrap();
    let sessions = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let cancelled = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let (opened, folder, imported) = (
        Opened::default(),
        // Helios's first-run setup done: the library has its folder, so
        // the import window opens at once.
        Arc::new(Folder(std::sync::Mutex::new(Some(std::env::temp_dir())))),
        Imported::default(),
    );
    let mut shell = Shell::new(helios_panels(), None);
    shell.add_import_connector(Arc::new(Picks {
        sessions: sessions.clone(),
        expired: 0,
        end,
        cancelled: cancelled.clone(),
        slow,
    }));
    shell.set_import_browser(opened.opener());
    let seen = imported.clone();
    shell.set_import_remote(Arc::new(
        move |job: helios_gui::shell::RemoteImport, emit: &mut dyn FnMut(&Value)| {
            let ids: Vec<String> = job.items.iter().map(|i| i.id.0.clone()).collect();
            for id in &ids {
                emit(&json!({ "item": id, "status": "added" }));
            }
            let into = job.args["into"].as_str().map(String::from);
            let added = ids.len() as u64;
            seen.lock().unwrap().push((into, ids));
            Ok(helios_library::import::Report {
                added,
                files: added,
                ..Default::default()
            })
        },
    ));
    // `p1` is in the Library already.
    shell.set_import_remote_known(Arc::new(|_, items| {
        items.iter().map(|i| i.id.0 == "p1").collect()
    }));
    shell.set_import_library_folder(folder.clone());
    shell.set_import_accounts(book.clone(), secrets.clone());
    if let Some(doc) = sources {
        let doc = doc.replace("{account}", &account.id);
        shell.keep_import_sources_with(
            Box::new(move || Ok(Some(doc.clone()))),
            Box::new(|_| Ok(())),
        );
    }
    // Tall enough for the Detail column to show the shared choices and
    // the account's whole part (a status line, its links and Cancel)
    // without scrolling.
    let mut h = headless::harness(shell, vec2(1280.0, 1100.0));
    h.run();
    run(&mut h, "library.importWindow", Value::Null, Origin::User).unwrap();
    // An account to reconnect is said with its warning mark.
    let listed = |h: &Harness<'_, Shell>| {
        ["ann@example.org", "ann@example.org, ▲"]
            .into_iter()
            .find(|l| h.query_all_by_label(l).next().is_some())
    };
    until(&mut h, "the account listed", |h| listed(h).is_some());
    let name = listed(&h).expect("listed");
    click(&mut h, name);
    PickingWorld {
        h,
        opened,
        folder,
        imported,
        sessions,
        cancelled,
        book,
        secrets,
        account: account.id,
    }
}

/// The whole flow from a fresh profile past Helios's first-run setup (no
/// saved source, no Into), the account not connected yet: connect it in the
/// Detail column, choose photos, see them in the middle, import them.
/// No folder is ever asked: they go to the connector's `download`
/// folder, shown pre-filled in the Parameters.
#[test]
fn from_a_fresh_profile_connect_choose_and_import_into_the_download_folder() {
    let (mut h, opened, folder, imported, _) =
        picking_world_with(None, End::Done, AccountState::NotConnected);
    let connect = "Connect Test server";
    until(&mut h, connect, |h| shown(h, connect));
    // Pre-filled, editable; no Into nor Name for a download.
    assert!(shown(&h, "Download into"));
    assert!(
        h.query_all_by_value(DOWNLOAD).next().is_some(),
        "pre-filled"
    );
    assert!(!shown(&h, "Copy into the Library"));
    h.get_by_label(connect).click();
    until(&mut h, "the form", |h| connection(h)["state"] == "form");
    run(
        &mut h,
        "import.connectionAnswer",
        json!({ "values": { "host": "example.org", "user": "ann", "password": "right" } }),
        Origin::User,
    )
    .unwrap();
    until(&mut h, "connected", |h| {
        connection(h)["state"] == "connected"
    });
    h.get_by_label("Close").click();
    until(&mut h, "the dialog closed", |h| connection(h).is_null());
    until(&mut h, CHOOSE, |h| shown(h, CHOOSE));
    h.get_by_label(CHOOSE).click();
    until(&mut h, "the chosen photos in the grid", |h| {
        h.state().import_cells().len() == 2
    });
    // In the middle, beside the Detail column's "Choose more…".
    let more = h.get_by_label("Choose more…").rect();
    let middle = h.get_by_label("New only").rect();
    assert!(middle.right() <= more.left(), "{middle:?} beside {more:?}");
    assert!(imported.lock().unwrap().is_empty(), "nothing before Import");
    click(&mut h, "Import 1");
    until(&mut h, "the chosen photos imported", |_| {
        !imported.lock().unwrap().is_empty()
    });
    assert_eq!(
        imported.lock().unwrap()[0],
        (Some("/photos/ann@example.org".into()), vec!["p2".into()])
    );
    assert_eq!(opened.urls(), ["https://picker.example.org/pick/s1"]);
    // Nothing asked, nothing remembered as the library's.
    let app = h.state().app().handle().clone();
    let files = app
        .service(&egui_pop::api::files::FILES)
        .expect("the files service");
    assert!(files.open_ids().is_empty(), "no folder chooser");
    assert_eq!(*folder.0.lock().unwrap(), Some(std::env::temp_dir()));
}

/// A saved source of the account, its own download folder set.
const OWN_INTO: &str = "[[source]]\nconnector = \"fake-picks\"\naccount = \"{account}\"\n\n[source.params]\ndownload = \"/photos/picked\"\n";

#[test]
fn a_source_s_own_download_folder_takes_the_picked_photos_without_asking() {
    let (mut h, opened, folder, imported, _) = picking_world(Some(OWN_INTO.into()));
    assert_eq!(h.state().import_sources().len(), 1, "the source read");
    h.get_by_label(CHOOSE).click();
    until(&mut h, "the chosen photos in the grid", |h| {
        shown(h, "Import 1")
    });
    click(&mut h, "Import 1");
    until(&mut h, "the chosen photos imported", |_| {
        !imported.lock().unwrap().is_empty()
    });
    assert_eq!(
        imported.lock().unwrap()[0].0.as_deref(),
        Some("/photos/picked")
    );
    assert_eq!(opened.urls().len(), 1);
    // Nothing asked, nothing remembered as the library's.
    assert!(!shown(&h, "Choose the folder…"));
    assert_eq!(*folder.0.lock().unwrap(), Some(std::env::temp_dir()));
}

/// Photos chosen through a (fake) remote connector end as every import
/// does (`helios_gui::import_end`): once, through `import.ended`, its
/// listeners in the declared order, the host's backups and Library fill
/// asked once, the cameras' looks put on by the desktop, the end in the
/// Log panel: the same order and effects as the `library.import` command
/// and the node's promise (`import_end`'s tests).
#[test]
fn photos_chosen_through_a_remote_connector_end_through_import_ended() {
    use helios_gui::import_end::{self, ORDER};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (mut h, _opened, _folder, imported, _) = picking_world(None);
    let (backups, refills, looks) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicUsize::new(0)),
    );
    let looked = looks.clone();
    h.state_mut().set_import_ends(
        Some(Arc::new(move |_changes| {
            looked.fetch_add(1, Ordering::SeqCst);
            Ok(1)
        })),
        egui::Context::default(),
    );
    let asked = backups.clone();
    h.state()
        .listen_import_ended_by(import_end::BACKUPS, move |end| {
            if end.outcome.is_ok() {
                asked.fetch_add(1, Ordering::SeqCst);
            }
        })
        .unwrap();
    let filled = refills.clone();
    h.state()
        .listen_import_ended_by(import_end::REFILL, move |_| {
            filled.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
    let handle = h.state().app().handle().clone();
    let since = handle.last_event();
    let is_end = |name: &str| name == import_end::ENDED || name == import_end::FAILED;
    h.get_by_label(CHOOSE).click();
    until(&mut h, "the chosen photos in the grid", |h| {
        shown(h, "Import 1")
    });
    click(&mut h, "Import 1");
    until(&mut h, "the import's end", |_| {
        handle.events_since(since).iter().any(|e| is_end(&e.name))
    });
    h.run_steps(3);
    let ends: Vec<_> = handle
        .events_since(since)
        .into_iter()
        .filter(|e| is_end(&e.name))
        .collect();
    assert_eq!(ends.len(), 1, "one end");
    let end = &ends[0];
    assert_eq!(end.name, import_end::ENDED, "{}", end.data);
    let ran: Vec<&str> = end.data["ran"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let declared: Vec<&str> = ORDER.iter().map(|(id, _)| *id).collect();
    assert_eq!(ran, declared, "the declared order");
    assert_eq!(end.data["origin"], "user");
    assert_eq!(end.data["report"]["added"], 1, "{}", end.data);
    assert_eq!(end.data["camera_looks"], 1);
    assert_eq!(imported.lock().unwrap().len(), 1, "imported once");
    assert_eq!(
        (
            backups.load(Ordering::SeqCst),
            refills.load(Ordering::SeqCst),
            looks.load(Ordering::SeqCst)
        ),
        (1, 1, 1),
        "backups, Library fill and cameras' looks, once each"
    );
    assert!(
        h.state()
            .log()
            .entries()
            .iter()
            .any(|e| e.message.english.contains("photos imported")),
        "the end in the Log panel"
    );
}

/// A connector declaring three browsers: the Contents column offers
/// them for its account, the one chosen is kept on the source and comes
/// back when the sources are read again.
#[test]
fn an_account_source_offers_its_connectors_three_browsers_and_keeps_the_one_chosen() {
    use helios_connect::Browser;
    let (_world, mut h) = world();
    let kept = keep_sources(&mut h);
    wizard_signed_in(&mut h);
    click(&mut h, "Next");
    click(&mut h, "Next");
    click(&mut h, "Add the source");
    until(&mut h, "the switch", |h| shown(h, "Albums"));
    let (offered, current) = h.state().import_source_browsers();
    assert_eq!(
        offered,
        [Browser::Folder, Browser::Collections, Browser::Timeline]
    );
    assert_eq!(current, Some(Browser::Folder));
    for label in ["Browse", "All photos", "Albums", "By date"] {
        assert!(shown(&h, label), "{label}");
    }
    assert!(!shown(&h, "Folder tree") && !shown(&h, "Choose in the service's page"));
    // Nothing lists an account's photos yet: said, no grid of folders.
    assert!(shown(
        &h,
        "Helios does not list this source's photos here yet."
    ));
    click(&mut h, "By date");
    assert_eq!(
        h.state().import_source_browsers().1,
        Some(Browser::Timeline)
    );
    assert_eq!(
        h.state().import_sources()[0].browser,
        Some(Browser::Timeline)
    );
    let text = kept.borrow().clone().unwrap_or_default();
    assert!(text.contains("browser = \"timeline\""), "{text}");
    // Read again, as after a restart: shown by date.
    let (read, write) = (kept.clone(), kept.clone());
    h.state_mut().keep_import_sources_with(
        Box::new(move || Ok(read.borrow().clone())),
        Box::new(move |text| {
            *write.borrow_mut() = Some(text.to_string());
            Ok(())
        }),
    );
    let account = h.state().import_sources()[0].account.clone().unwrap();
    h.state_mut().select_import_account(&account);
    h.run_steps(3);
    assert_eq!(
        h.state().import_source_browsers().1,
        Some(Browser::Timeline)
    );
}

/// A connector that picks in its service's page alone (Google Photos):
/// no switch, the Detail column shows the account once, its menu, and
/// its one primary action.
#[test]
fn a_picking_source_shows_its_account_once_and_one_primary_action() {
    use helios_connect::Browser;
    let (h, _opened, _folder, _imported, _) = picking_world(None);
    assert!(shown(
        &h,
        "Test server opens in your browser. Choose your photos, press Done there, then come back here."
    ));
    assert_eq!(
        h.state().import_source_browsers(),
        (vec![Browser::Picker], Some(Browser::Picker))
    );
    for label in ["Browse", "All photos", "By date", "Albums", "Folder tree"] {
        assert!(!shown(&h, label), "{label}");
    }
    // Under Services, one row; the header line names the same account,
    // with its menu.
    assert!(shown(&h, "Services"));
    assert!(!shown(&h, "Accounts"));
    assert_eq!(h.query_all_by_label("ann@example.org").count(), 2);
    assert!(shown(&h, "Account"));
    // One button only says "Choose photos", and none says "pick".
    assert_eq!(h.query_all_by_label(CHOOSE).count(), 1);
    for word in ["Pick photos", "Pick more", "picking"] {
        assert!(
            h.query_all_by_label_contains(word).next().is_none(),
            "{word}"
        );
    }
}

/// The import window's three zones: the sources left, the photos in the
/// middle, the selected source's detail right. The account selected, its
/// connector's section (its name, "Choose photos") is in the right zone,
/// below the choices every source shares; the middle only says where to
/// choose.
#[test]
fn the_selected_source_s_connector_shows_its_detail_on_the_right() {
    let (h, _opened, _folder, _imported, _) = picking_world(None);
    for heading in ["Sources", "Contents", "Choices", "Import profile"] {
        assert!(shown(&h, heading), "{heading}");
    }
    let middle = h
        .get_by_label("Choose photos in the panel on the right: they show here.")
        .rect();
    let choose = h.get_by_label(CHOOSE).rect();
    assert!(
        choose.left() >= middle.right(),
        "Choose photos in the right zone: {choose:?} beside {middle:?}"
    );
    // The connector's section is headed by its name, in the right zone,
    // below the profile in use.
    let section = h
        .query_all_by_label("Test server")
        .map(|n| n.rect())
        .find(|r| r.left() >= middle.right())
        .expect("the connector's name heads its section");
    let duplicates = h.get_by_label("Import profile").rect();
    assert!(duplicates.left() >= middle.right());
    assert!(duplicates.top() < section.top());
    assert!(section.top() < choose.top());
}

/// While the service's page is open: a status line in the Detail
/// column, never a dialog, with Cancel back to the primary action.
#[test]
fn choosing_waits_on_a_status_line_and_cancel_goes_back() {
    let (mut h, opened, _folder, imported, _) =
        picking_world_with(None, End::Wait, AccountState::Connected);
    until(&mut h, CHOOSE, |h| shown(h, CHOOSE));
    h.get_by_label(CHOOSE).click();
    until(&mut h, "the status line", |h| {
        shown(
            h,
            "Choose your photos in the browser, press Done there, then come back here.",
        )
    });
    assert_eq!(opened.urls().len(), 1);
    for label in [
        "The page did not open?",
        "Open it again",
        "Copy the link",
        "Cancel",
    ] {
        assert!(shown(&h, label), "{label}");
    }
    // The window stays usable: the Sources column still answers.
    assert!(shown(&h, "Add…"));
    h.run_steps(4);
    // The status line's Cancel, above the footer's.
    let cancel = h
        .query_all_by_label("Cancel")
        .min_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .expect("the status line's Cancel");
    cancel.scroll_to_me();
    cancel.click();
    until(&mut h, "back to the primary action", |h| shown(h, CHOOSE));
    assert!(h.state().import_window_open(), "the window still open");
    assert!(imported.lock().unwrap().is_empty());
}

/// A picking under way on the account, its service's page open: what
/// [`signing_out_during_a_pick_cancels_it_first`] and
/// [`removing_an_account_during_a_pick_cancels_it_first`] start from.
fn picking_under_way() -> PickingWorld {
    let mut w = picking_world_whole(None, End::Wait, AccountState::Connected);
    until(&mut w.h, CHOOSE, |h| shown(h, CHOOSE));
    w.h.get_by_label(CHOOSE).click();
    until(&mut w.h, "the status line", |h| {
        shown(
            h,
            "Choose your photos in the browser, press Done there, then come back here.",
        )
    });
    assert_eq!(w.cancelled.load(std::sync::atomic::Ordering::SeqCst), 0);
    w
}

/// Waits for the picking's thread to see its cancel: it ends at once,
/// never at its deadline half an hour later.
fn until_pick_cancelled(w: &mut PickingWorld) {
    let cancelled = w.cancelled.clone();
    until(&mut w.h, "the picking cancelled", move |_| {
        cancelled.load(std::sync::atomic::Ordering::SeqCst) == 1
    });
}

/// Signing an account out while its photos are being chosen: the picking
/// is cancelled (its thread ends at once, never left to run on a signed-out
/// account), the keyring forgets its token, and the import window says it
/// is not connected in the same pass.
#[test]
fn signing_out_during_a_pick_cancels_it_first() {
    let mut w = picking_under_way();
    let id = w.account.clone();
    run(
        &mut w.h,
        "import.signOut",
        json!({ "account": id }),
        Origin::User,
    )
    .unwrap();
    assert!(
        shown(&w.h, "This account is not connected."),
        "the Detail column follows in the same pass"
    );
    assert!(!shown(
        &w.h,
        "Choose your photos in the browser, press Done there, then come back here."
    ));
    assert_eq!(w.secrets.get(&id, "refresh_token").unwrap(), None);
    assert_eq!(
        w.book.account(&id).unwrap().unwrap().state,
        AccountState::NotConnected
    );
    until_pick_cancelled(&mut w);
    // Still listed, to connect again.
    assert!(shown(&w.h, "ann@example.org"));
}

/// Removing an account (Settings > Accounts' Disconnect, no source using
/// it) while its photos are being chosen: the picking is cancelled, its
/// token and document forgotten, and the import window's Sources column
/// no longer lists it in the same pass.
#[test]
fn removing_an_account_during_a_pick_cancels_it_first() {
    let mut w = picking_under_way();
    let id = w.account.clone();
    run(
        &mut w.h,
        "import.disconnect",
        json!({ "account": id }),
        Origin::User,
    )
    .unwrap();
    assert!(
        !shown(&w.h, "ann@example.org"),
        "the Sources column follows in the same pass"
    );
    assert!(w.book.account(&id).unwrap().is_none());
    assert_eq!(w.secrets.get(&id, "refresh_token").unwrap(), None);
    until_pick_cancelled(&mut w);
}

/// The listeners of `account.signedOut` and `account.removed` as the
/// desktop registers them, in the order they run: a reviewed dump
/// (`tests/bus/accounts.txt`). The picking cancelled first, then the
/// secrets, then whoever shows the account.
#[test]
fn the_account_points_listeners_run_in_a_declared_order() {
    let (_world, h) = world();
    assert_eq!(
        helios_gui::account_gone::order(&*h.state().app().handle().bus()),
        include_str!("../bus/accounts.txt")
    );
}

/// Signing out is said once on the journal, with the listeners that ran
/// in their order.
#[test]
fn signing_out_is_said_once_with_the_listeners_that_ran() {
    let mut w = picking_under_way();
    let id = w.account.clone();
    let since = w.h.state().app().handle().last_event();
    run(
        &mut w.h,
        "import.signOut",
        json!({ "account": id }),
        Origin::User,
    )
    .unwrap();
    let said: Vec<_> =
        w.h.state()
            .app()
            .handle()
            .events_since(since)
            .into_iter()
            .filter(|e| e.name == "helios.account.signedOut")
            .collect();
    assert_eq!(said.len(), 1, "said once");
    let ran: Vec<&str> = helios_gui::account_gone::ORDER
        .iter()
        .map(|(id, _, _)| *id)
        .collect();
    assert_eq!(said[0].data["ran"], json!(ran));
    assert_eq!(said[0].data["account"], json!(id));
}

/// Left without Done: said plainly, and the primary action again.
#[test]
fn nothing_chosen_says_so_and_offers_to_choose_again() {
    let (mut h, opened, _folder, imported, _) =
        picking_world_with(None, End::Nothing, AccountState::Connected);
    until(&mut h, CHOOSE, |h| shown(h, CHOOSE));
    h.get_by_label(CHOOSE).click();
    until(&mut h, "nothing said", |h| {
        shown(h, "No photos were chosen.")
    });
    assert!(shown(&h, CHOOSE));
    assert_eq!(opened.urls().len(), 1);
    assert!(imported.lock().unwrap().is_empty());
}

/// The service unreachable: why, and "Try again", which opens a new page.
#[test]
fn an_unreachable_service_says_why_and_offers_to_try_again() {
    let (mut h, opened, _folder, _imported, _) =
        picking_world_with(None, End::Down, AccountState::Connected);
    until(&mut h, CHOOSE, |h| shown(h, CHOOSE));
    h.get_by_label(CHOOSE).click();
    until(&mut h, "the reason said", |h| {
        h.query_all_by_label_contains("Could not reach Test server: ")
            .next()
            .is_some()
    });
    h.run_steps(4);
    h.get_by_label("Try again").click();
    until(&mut h, "a new page", |_| opened.urls().len() == 2);
}

/// The service refuses the account: said in one sentence, the row marked
/// "needs reconnecting", and the one action is its reconnection.
#[test]
fn a_refused_account_says_so_and_offers_its_reconnection() {
    let (mut h, _opened, _folder, _imported, _) =
        picking_world_with(None, End::Refused, AccountState::Connected);
    until(&mut h, CHOOSE, |h| shown(h, CHOOSE));
    h.get_by_label(CHOOSE).click();
    let refused = "▲ Test server no longer lets Helios read this account.";
    until(&mut h, "refused said", |h| {
        shown(h, refused) && shown(h, "Reconnect ann@example.org")
    });
    until(&mut h, "the row marked", |h| shown(h, "needs reconnecting"));
    // An account already known to need it opens on the same state.
    let needs = AccountState::NeedsAttention {
        step: None,
        why: "refused".into(),
        refused: true,
    };
    let (mut h, ..) = picking_world_with(None, End::Done, needs);
    until(&mut h, "refused said", |h| {
        shown(h, refused) && shown(h, "Reconnect ann@example.org") && !shown(h, CHOOSE)
    });
    h.get_by_label("Reconnect ann@example.org").click();
    h.run_steps(3);
}

/// An account and its saved source from an earlier run, whose access
/// lapsed since: the first page is refused, the account reconnected, and
/// choosing photos opens a new page whose photos fill the grid, never the
/// refusal again.
#[test]
fn an_existing_account_reconnected_after_a_refusal_chooses_photos_again() {
    let (mut h, opened, _folder, _imported, _) = picking_world_with(
        Some(OWN_INTO.into()),
        End::RefusedOnce,
        AccountState::Connected,
    );
    assert_eq!(h.state().import_sources().len(), 1, "the source read");
    until(&mut h, CHOOSE, |h| shown(h, CHOOSE));
    h.get_by_label(CHOOSE).click();
    let refused = "▲ Test server no longer lets Helios read this account.";
    until(&mut h, "refused said", |h| {
        shown(h, refused) && shown(h, "Reconnect ann@example.org")
    });
    h.run_steps(2);
    h.get_by_label("Reconnect ann@example.org").click();
    until(&mut h, "the form", |h| connection(h)["state"] == "form");
    run(
        &mut h,
        "import.connectionAnswer",
        json!({ "values": { "host": "example.org", "user": "ann", "password": "right" } }),
        Origin::User,
    )
    .unwrap();
    until(&mut h, "connected", |h| {
        connection(h)["state"] == "connected"
    });
    h.get_by_label("Close").click();
    until(&mut h, "the dialog closed", |h| connection(h).is_null());
    // Connected again: the primary action, not the refusal of before.
    until(&mut h, "the primary action back", |h| {
        shown(h, CHOOSE) && !shown(h, refused)
    });
    h.get_by_label(CHOOSE).click();
    until(&mut h, "the chosen photos in the grid", |h| {
        h.state().import_cells().len() == 2
    });
    assert_eq!(
        opened.urls(),
        [
            "https://picker.example.org/pick/s1",
            "https://picker.example.org/pick/s2"
        ]
    );
}

/// The account's menu: "Manage accounts…" opens Settings > Accounts.
#[test]
fn the_account_menu_opens_settings_accounts() {
    let (mut h, ..) = picking_world(None);
    click(&mut h, "Account");
    for label in ["Reconnect", "Use another account…", "Manage accounts…"] {
        assert!(shown(&h, label), "{label}");
    }
    click(&mut h, "Manage accounts…");
    until(&mut h, "Settings > Accounts", |h| {
        h.state()
            .app()
            .handle()
            .service(&egui_pop::api::admin::ADMIN)
            .is_some_and(|a| {
                a.is_open()
                    && a.shown()
                        .0
                        .as_deref()
                        .is_some_and(|p| p.starts_with("accounts"))
            })
    });
}

/// [`Picks`] signing in through OAuth asking who the account is (the
/// `email` scope), as Google Photos does.
struct PicksAsking(Picks);

impl helios_connect::ConnectorProvider for PicksAsking {
    fn manifest(&self) -> helios_connect::ConnectorManifest {
        let mut m = self.0.manifest();
        m.connect.insert(
            0,
            helios_connect::ConnectStep {
                id: "sign-in".into(),
                kind: helios_connect::StepKind::Oauth {
                    authorize: "https://accounts.example.org/auth".into(),
                    token: "https://accounts.example.org/token".into(),
                    scopes: vec!["photos".into(), "openid".into(), "email".into()],
                    revoke: None,
                    client_id: None,
                },
            },
        );
        m
    }

    fn create(
        &self,
        settings: &helios_connect::Settings,
        services: &helios_connect::ConnectorServices,
    ) -> Result<Box<dyn helios_connect::Connector>, helios_connect::ConnectorError> {
        self.0.create(settings, services)
    }
}

#[test]
fn an_account_shows_its_address_and_one_signed_in_before_offers_a_reconnection() {
    use helios_connect::account::{Account, EMAIL};
    use helios_connect::oauth::CLIENT_ID;
    let book = Arc::new(MemoryAccounts::default());
    let mut known = Account::new(PICKS, "Fake picks", &[]);
    known.state = AccountState::Connected;
    known.facts.insert(CLIENT_ID.into(), "client".into());
    known.facts.insert(EMAIL.into(), "ann@example.com".into());
    book.save(&known).unwrap();
    let mut old = Account::new(PICKS, "Fake picks", std::slice::from_ref(&known));
    old.state = AccountState::Connected;
    old.facts.insert(CLIENT_ID.into(), "client".into());
    book.save(&old).unwrap();
    let mut shell = Shell::new(helios_panels(), None);
    shell.add_import_connector(Arc::new(PicksAsking(Picks {
        sessions: Arc::default(),
        expired: 0,
        end: End::Done,
        cancelled: Arc::default(),
        slow: SlowPick::default(),
    })));
    shell.set_import_remote(Arc::new(
        |_: helios_gui::shell::RemoteImport, _: &mut dyn FnMut(&Value)| {
            Ok(helios_library::import::Report::default())
        },
    ));
    shell.set_import_accounts(book, Arc::new(MemorySecrets::default()));
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.run();
    run(&mut h, "library.importWindow", Value::Null, Origin::User).unwrap();
    // Each account once: its name, its address under it; the old one
    // marked, in a word on its row.
    until(&mut h, "the account's address", |h| {
        shown(h, "ann@example.com")
    });
    // The old one's name is said with its warning mark.
    assert_eq!(h.query_all_by_label("Fake picks").count(), 1);
    assert_eq!(h.query_all_by_label("Fake picks, ▲").count(), 1);
    assert_eq!(
        said_in_lines(&h, "needs reconnecting"),
        1,
        "the old account only"
    );
    // Selected, the old account's one action is its reconnection.
    h.get_by_label("Fake picks, ▲").click();
    until(&mut h, "the reconnection offered", |h| {
        shown(h, "Reconnect once to show which account this is.") && shown(h, "Reconnect")
    });
    // Settings > Accounts says the same.
    let rows = run(&mut h, "import.accounts", Value::Null, Origin::User).unwrap();
    let row = |id: &str| {
        rows["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .cloned()
            .unwrap()
    };
    let (k, o) = (row(&known.id), row(&old.id));
    assert_eq!(k["label"], "Fake picks — ann@example.com");
    assert_eq!(k["email"], "ann@example.com");
    assert_eq!(k["tone"], "success");
    assert_eq!(o["label"], "Fake picks");
    assert_eq!(o["why"], "Reconnect to see the account");
    assert_eq!(o["tone"], "warning");
}

/// Done on the service's page fills the ordinary grid: the photos
/// chosen, the one in the Library marked and left out while "New only"
/// is on, Select and the footer as for a card; nothing is fetched before
/// Import.
#[test]
fn the_chosen_photos_fill_the_grid_with_the_library_s_marked() {
    let (mut h, opened, _folder, imported, _) = picking_world(Some(OWN_INTO.into()));
    h.get_by_label(CHOOSE).click();
    until(&mut h, "the chosen photos in the grid", |h| {
        h.state().import_cells().len() == 2
    });
    let cells = h.state().import_cells();
    let names: Vec<&str> = cells.iter().map(|c| c.0.as_str()).collect();
    assert_eq!(names, ["IMG_0001.JPG", "IMG_0002.JPG"]);
    // `p1` is in the Library: marked, and not taken while New only is on.
    assert_eq!(cells.iter().map(|c| c.2).collect::<Vec<_>>(), [true, false]);
    assert_eq!(h.state().import_counts().selected, 1);
    for label in ["New only", "Select:", "Choose more…", "Account", "Import 1"] {
        assert!(shown(&h, label), "{label}");
    }
    assert!(!shown(&h, CHOOSE), "the grid replaces the primary action");
    until(&mut h, "the badge shown", |h| {
        h.query_all_by_label_contains("in your Library")
            .next()
            .is_some()
    });
    // New only off: both are taken; Select none: none.
    click(&mut h, "New only");
    until(&mut h, "both taken", |h| shown(h, "Import 2"));
    click(&mut h, "none");
    until(&mut h, "none taken", |h| {
        h.state().import_counts().selected == 0
    });
    click(&mut h, "all");
    until(&mut h, "both taken again", |h| shown(h, "Import 2"));
    assert!(imported.lock().unwrap().is_empty(), "nothing fetched yet");
    assert_eq!(opened.urls().len(), 1);
}

/// "Choose more…" opens a new page; what it chose joins the grid (a photo
/// chosen twice listed once), and the footer's Import imports them all,
/// as a card's import ends: the window closed, the end in the Log panel.
#[test]
fn choose_more_adds_to_the_grid_and_import_takes_them_at_once() {
    let (mut h, opened, _folder, imported, sessions) = picking_world(Some(OWN_INTO.into()));
    h.get_by_label(CHOOSE).click();
    until(&mut h, "the first photos in the grid", |h| {
        h.state().import_cells().len() == 2
    });
    h.run_steps(2);
    click(&mut h, "Choose more…");
    until(&mut h, "the second page's photos added", |h| {
        h.state().import_cells().len() == 3
    });
    assert_eq!(sessions.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert_eq!(
        opened.urls(),
        [
            "https://picker.example.org/pick/s1",
            "https://picker.example.org/pick/s2"
        ]
    );
    until(&mut h, "two new taken", |h| shown(h, "Import 2"));
    assert!(imported.lock().unwrap().is_empty(), "nothing before Import");
    click(&mut h, "Import 2");
    until(&mut h, "both pages' photos imported", |_| {
        imported.lock().unwrap().len() == 2
    });
    // Each page's photos through its own session, into the source's
    // download folder.
    let done = imported.lock().unwrap().clone();
    assert_eq!(done[0], (Some("/photos/picked".into()), vec!["p2".into()]));
    assert_eq!(done[1], (Some("/photos/picked".into()), vec!["p3".into()]));
    assert!(!h.state().import_window_open(), "closed as a card's import");
    until(&mut h, "the import's end said", |h| {
        h.state()
            .log()
            .entries()
            .iter()
            .any(|e| e.message.english.starts_with("2 photos imported"))
    });
}

/// The log file, as the desktop writes it: egui-pop's `Logs`, the `log`
/// facade's logger, in a folder of its own, at every level. One per test
/// process.
fn logs() -> &'static egui_pop::platform::logs::Logs {
    use egui_pop::platform::logs::{LevelFilter, Logs};
    static LOGS: std::sync::OnceLock<Logs> = std::sync::OnceLock::new();
    LOGS.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("helios-accounts-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let logs = Logs::new(dir, "helios");
        logs.install()
            .expect("the log file is the process's logger");
        logs.set_level(LevelFilter::Trace);
        logs
    })
}

/// What the log file holds.
fn logged() -> String {
    std::fs::read_to_string(logs().path()).unwrap_or_default()
}

/// Helios's own warnings reach the log file, their target named: a
/// picking that failed (its session expired), and a notice the window
/// shows.
#[test]
fn a_failed_picking_and_a_warning_notice_are_written_to_the_log_file() {
    logs();
    let book = Arc::new(MemoryAccounts::default());
    let secrets = Arc::new(MemorySecrets::default());
    let mut account = helios_connect::account::Account::new(PICKS, "ann@example.org", &[]);
    account.state = AccountState::Connected;
    book.save(&account).unwrap();
    let mut shell = Shell::new(helios_panels(), None);
    shell.add_import_connector(Arc::new(Picks {
        sessions: Arc::default(),
        expired: 1,
        end: End::Wait,
        cancelled: Arc::default(),
        slow: SlowPick::default(),
    }));
    shell.set_import_browser(Opened::default().opener());
    shell.set_import_remote(Arc::new(
        |_: helios_gui::shell::RemoteImport, _: &mut dyn FnMut(&Value)| {
            Ok(helios_library::import::Report::default())
        },
    ));
    shell.set_import_accounts(book, secrets);
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.run();
    run(&mut h, "library.importWindow", Value::Null, Origin::User).unwrap();
    until(&mut h, "the account listed", |h| {
        shown(h, "ann@example.org")
    });
    click(&mut h, "ann@example.org");
    until(&mut h, CHOOSE, |h| shown(h, CHOOSE));
    h.get_by_label(CHOOSE).click();
    until(&mut h, "the page said closed", |h| {
        shown(
            h,
            "The Test server page has closed. Open it again to choose your photos.",
        )
    });
    let line = format!(
        "WARN  helios_gui::shell::import_accounts: picking from {PICKS}: the session expired"
    );
    assert!(logged().contains(&line), "no `{line}` in:\n{}", logged());
    h.state_mut().notify(
        helios_gui::dialogs::Level::Warning,
        helios_core::Message::plain("a warning the window shows"),
    );
    let line = "WARN  helios: a warning the window shows";
    assert!(logged().contains(line), "no `{line}` in:\n{}", logged());
}

/// The row of the account `id` in `import.accounts`.
fn account_row(h: &mut Harness<'_, Shell>, id: &str) -> Value {
    let rows = run(h, "import.accounts", Value::Null, Origin::User).unwrap();
    rows["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == id)
        .cloned()
        .unwrap_or(Value::Null)
}

/// Settings > Accounts manages the accounts: each listed with the saved
/// sources using it, its last use and its status; a token the service
/// refused shows "Access refused", and Reconnect makes it OK again; an
/// account is renamed in place; Disconnect revokes and forgets its
/// tokens and asks what to do with its sources: kept with the account,
/// or forgotten with it (an Undo of the import window brings the source
/// back). No token reaches the accessibility tree, a log or a file.
#[test]
fn settings_accounts_manages_the_accounts_with_their_sources_and_never_shows_a_token() {
    const ANN_TOKEN: &str = "tok-ann-never-shown-1234";
    const BOB_TOKEN: &str = "tok-bob-never-shown-5678";
    logs();
    let (world, mut h) = world();
    let mut ann = helios_connect::account::Account::new(ID, "Test server", &[]);
    ann.label = "ann@nas.local".into();
    ann.facts.insert("host".into(), "nas.local".into());
    ann.secrets.push("refresh_token".into());
    ann.state = AccountState::Connected;
    ann.last_used = Some(1_700_000_000);
    world.book.save(&ann).unwrap();
    world
        .secrets
        .set(&ann.id, "refresh_token", ANN_TOKEN)
        .unwrap();
    let mut bob =
        helios_connect::account::Account::new(ID, "Test server", std::slice::from_ref(&ann));
    bob.label = "bob@nas.local".into();
    bob.secrets.push("refresh_token".into());
    bob.state = AccountState::Connected;
    world.book.save(&bob).unwrap();
    world
        .secrets
        .set(&bob.id, "refresh_token", BOB_TOKEN)
        .unwrap();
    // A saved source on Ann's account, as the node keeps it.
    let kept = std::rc::Rc::new(std::cell::RefCell::new(Some(format!(
        "[[source]]\nconnector = \"{ID}\"\nname = \"Ann's photos\"\naccount = \"{}\"\n",
        ann.id
    ))));
    let (read, write) = (kept.clone(), kept.clone());
    h.state_mut().keep_import_sources_with(
        Box::new(move || Ok(read.borrow().clone())),
        Box::new(move |text| {
            *write.borrow_mut() = Some(text.to_string());
            Ok(())
        }),
    );

    // The list: the sources using each account, its last use, its status.
    let row = account_row(&mut h, &ann.id);
    assert_eq!(row["usedBy"], "Ann's photos", "{row}");
    assert_eq!(row["sources"], json!(["Ann's photos"]));
    assert_eq!(row["used"], true);
    assert_eq!(row["status"], "ok");
    assert_eq!(row["statusText"], "OK");
    assert_eq!(row["lastUsed"], 1_700_000_000);
    assert_ne!(row["lastUsedText"], "Never");
    let row = account_row(&mut h, &bob.id);
    assert_eq!((&row["used"], &row["usedBy"]), (&json!(false), &json!("")));
    assert_eq!(row["lastUsedText"], "Never");
    let services = run(
        &mut h,
        "import.accountConnectors",
        Value::Null,
        Origin::User,
    )
    .unwrap();
    assert_eq!(services["connectors"][0]["connector"], ID, "{services}");

    // The service refused Ann's token while it was used.
    helios_connect::account::needs_attention(
        world.book.as_ref(),
        &ann.id,
        "the source refused the sign-in: reconnect",
    )
    .unwrap();
    let row = account_row(&mut h, &ann.id);
    assert_eq!(row["status"], "token-refused", "{row}");
    assert_eq!(row["statusText"], "Access refused");
    assert_eq!(row["tone"], "danger");

    // The page shows it all, with an action per case.
    run(
        &mut h,
        "admin.open",
        json!({ "path": "accounts/list" }),
        Origin::User,
    )
    .unwrap();
    until(&mut h, "the accounts page", |h| {
        shown(h, "Ann's photos")
            && shown(h, "Access refused")
            && shown(h, "Disconnect, keep its sources")
            && shown(h, "Disconnect")
            && shown(h, "Add account…")
    });

    // Reconnect replays the steps; the status is OK again, used now.
    run(
        &mut h,
        "import.reconnect",
        json!({ "account": ann.id }),
        Origin::User,
    )
    .unwrap();
    until(&mut h, "the form", |h| connection(h)["state"] == "form");
    run(
        &mut h,
        "import.connectionAnswer",
        json!({ "values": { "host": "nas.local", "user": "ann", "password": "right" } }),
        Origin::User,
    )
    .unwrap();
    until(&mut h, "connected", |h| {
        connection(h)["state"] == "connected"
    });
    let row = account_row(&mut h, &ann.id);
    assert_eq!(row["status"], "ok", "{row}");
    assert!(row["lastUsed"].as_u64().unwrap() > 1_700_000_000);

    // Renamed in place; its name before comes back, to rename it back.
    let renamed = run(
        &mut h,
        "import.renameAccount",
        json!({ "account": ann.id, "name": "Home NAS" }),
        Origin::User,
    )
    .unwrap();
    assert_eq!(renamed["before"], "ann@nas.local");
    assert_eq!(account_row(&mut h, &ann.id)["label"], "Home NAS");
    assert!(
        run(
            &mut h,
            "import.renameAccount",
            json!({ "account": ann.id, "name": " " }),
            Origin::User,
        )
        .is_err()
    );

    // An account no source uses is disconnected whole: token gone.
    run(
        &mut h,
        "import.disconnect",
        json!({ "account": bob.id }),
        Origin::User,
    )
    .unwrap();
    h.run_steps(3);
    assert!(world.book.account(&bob.id).unwrap().is_none());
    assert_eq!(world.secrets.get(&bob.id, "refresh_token").unwrap(), None);

    // One some source uses is not disconnected until told what to do
    // with them.
    world
        .secrets
        .set(&ann.id, "refresh_token", ANN_TOKEN)
        .unwrap();
    let mut a = world.book.account(&ann.id).unwrap().unwrap();
    a.secrets.push("refresh_token".into());
    world.book.save(&a).unwrap();
    run(
        &mut h,
        "import.disconnect",
        json!({ "account": ann.id }),
        Origin::User,
    )
    .unwrap();
    h.run_steps(3);
    assert!(
        h.state()
            .notices()
            .iter()
            .any(|n| n.text.contains("`sources` says what to do")),
        "the refusal is told"
    );
    assert_eq!(
        world
            .secrets
            .get(&ann.id, "refresh_token")
            .unwrap()
            .as_deref(),
        Some(ANN_TOKEN)
    );
    // Kept: the account stays, not connected, its source too.
    run(
        &mut h,
        "import.disconnect",
        json!({ "account": ann.id, "sources": "keep" }),
        Origin::User,
    )
    .unwrap();
    h.run_steps(3);
    assert_eq!(world.secrets.get(&ann.id, "refresh_token").unwrap(), None);
    assert_eq!(
        world.book.account(&ann.id).unwrap().unwrap().state,
        AccountState::NotConnected
    );
    assert_eq!(account_row(&mut h, &ann.id)["usedBy"], "Ann's photos");
    assert_eq!(h.state().import_sources().len(), 1);
    // Forgotten: the account and its source; Undo brings the source back.
    run(
        &mut h,
        "import.disconnect",
        json!({ "account": ann.id, "sources": "forget" }),
        Origin::User,
    )
    .unwrap();
    h.run_steps(3);
    assert!(world.book.account(&ann.id).unwrap().is_none());
    assert!(h.state().import_sources().is_empty());
    assert!(!kept.borrow().clone().unwrap_or_default().contains("Ann's"));
    h.state_mut().undo_import_source_choice();
    assert_eq!(h.state().import_sources().len(), 1);

    // No token anywhere it could leak.
    h.run_steps(3);
    let tree = format!("{:#?}", h.root());
    let logged = logged();
    let file = kept.borrow().clone().unwrap_or_default();
    let docs = format!("{:?}", world.book.accounts().unwrap());
    for token in [ANN_TOKEN, BOB_TOKEN] {
        assert!(!tree.contains(token), "not in the accessibility tree");
        assert!(!logged.contains(token), "never logged");
        assert!(!file.contains(token), "not in the sources' document");
        assert!(!docs.contains(token), "not in the accounts' documents");
    }
}

/// The desktop's node on a library in memory, its imports by rule run by
/// a stand-in that keeps each request and ends at once.
fn picking_node(
    requests: Arc<std::sync::Mutex<Vec<Value>>>,
) -> Arc<helios_inspect::client::Client> {
    let bus = Arc::new(helios_core::Bus::new());
    let vault = Arc::new(helios_vault::Vault::new(
        helios_vault::MemoryStore::default(),
    ));
    let jobs = helios_core::jobs::Jobs::new(bus.clone());
    let promises = helios_node_core::promises::Promises::new(vault.clone(), jobs.clone()).kind(
        "import",
        true,
        move |handle| {
            requests.lock().unwrap().push(handle.request().clone());
            handle.progress(1, Some(1), Some("IMG_0002.JPG"));
            handle.done(json!({ "report": { "added": 1 } }));
        },
    );
    let service =
        helios_node_core::endpoint::VaultService::new(vault.clone(), bus.clone(), jobs, "test")
            .with_promises(Arc::new(promises));
    let service = crate::node_layer::with_layer(service, &vault, &bus);
    Arc::new(helios_inspect::client::Client::in_process(Arc::new(service)).with_origin("user"))
}

/// On the desktop, whose imports run as its node's promises, the photos
/// chosen are handed to the node: Import answers at once with the
/// promise of their download (`library.import {remote}`, the choices
/// with it), the desktop's own download never runs, and the window stays
/// open showing the import's line.
#[test]
fn photos_chosen_are_imported_as_the_node_s_promise() {
    let (mut h, _opened, _folder, imported, _) = picking_world(None);
    let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
    h.state_mut()
        .follow_activity(picking_node(requests.clone()));
    h.get_by_label(CHOOSE).click();
    until(&mut h, "the chosen photos in the grid", |h| {
        h.state().import_cells().len() == 2
    });
    click(&mut h, "Import 1");
    until(&mut h, "the node's import asked", |_| {
        !requests.lock().unwrap().is_empty()
    });
    let request = requests.lock().unwrap()[0].clone();
    assert!(
        request["remote"]
            .as_str()
            .is_some_and(|k| k.starts_with("pick-")),
        "{request}"
    );
    assert_eq!(request["rule"], "all", "{request}");
    assert_eq!(request["into"], "/photos/ann@example.org", "{request}");
    assert!(request.get("paths").is_none(), "{request}");
    h.run_steps(4);
    assert!(
        imported.lock().unwrap().is_empty(),
        "the desktop's own download never ran"
    );
    assert!(h.state().import_window_open(), "the window stays");
}

/// A picking listed in pages shows its first page before the rest is
/// listed, with the count so far; an Import of the photos listed does not
/// end the picking, whose later pages still join the grid; the picking
/// ends once they are imported too.
#[test]
fn a_slow_picking_shows_its_first_page_and_an_early_import_keeps_the_rest() {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    let hold = Arc::new(AtomicBool::new(true));
    let slow = SlowPick {
        hold: Some(hold.clone()),
        ..SlowPick::default()
    };
    let ends = slow.ends.clone();
    let w = picking_world_slow(None, End::Done, AccountState::Connected, slow);
    let mut h = w.h;
    let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
    h.state_mut()
        .follow_activity(picking_node(requests.clone()));
    until(&mut h, CHOOSE, |h| shown(h, CHOOSE));
    h.get_by_label(CHOOSE).click();
    // The first page in the grid while the second is held.
    until(&mut h, "the first page in the grid", |h| {
        h.state().import_cells().len() == 2
    });
    until(&mut h, "the count so far", |h| {
        shown(h, "Listing… 2 photos so far")
    });
    // Import takes `p2` (`p1` is in the Library), the listing still held.
    click(&mut h, "Import 1");
    until(&mut h, "the node's import asked", |_| {
        requests.lock().unwrap().len() == 1
    });
    h.run_steps(4);
    assert_eq!(ends.load(SeqCst), 0, "the picking still listing: not ended");
    // The rest of the picking joins the grid.
    hold.store(false, SeqCst);
    until(&mut h, "the second page in the grid", |h| {
        h.state().import_cells().len() == 2 && shown(h, "Import 2")
    });
    assert!(
        !h.query_all_by_label_contains("so far").any(|_| true),
        "the listing over"
    );
    assert_eq!(ends.load(SeqCst), 0, "pages left to import: not ended");
    click(&mut h, "Import 2");
    until(&mut h, "the second import asked", |_| {
        requests.lock().unwrap().len() == 2
    });
    assert!(h.state().import_window_open(), "the window stays");
}

/// The test server, declaring one source per account (as a service whose
/// source is the account itself does).
struct OnePerAccount;

impl helios_connect::ConnectorProvider for OnePerAccount {
    fn manifest(&self) -> helios_connect::ConnectorManifest {
        let mut m = FakeProvider.manifest();
        m.setup = m.setup().map(|s| helios_connect::Setup {
            one_source_per_account: true,
            ..s
        });
        m
    }

    fn create(
        &self,
        settings: &helios_connect::Settings,
        services: &helios_connect::ConnectorServices,
    ) -> Result<Box<dyn helios_connect::Connector>, helios_connect::ConnectorError> {
        FakeProvider.create(settings, services)
    }
}

/// A connector declaring one source per account refuses a second source
/// on an account, and on another account signed in as the same identity,
/// in `import.sources.add` and in the wizard, which offers the source
/// already there instead. No connector is named by the window.
#[test]
fn one_source_per_account_refuses_a_second_and_offers_the_first() {
    use helios_connect::account::{Account, EMAIL};
    let book = Arc::new(MemoryAccounts::default());
    let mut first = Account::new(ID, "Test server", &[]);
    first.state = AccountState::Connected;
    first.facts.insert(EMAIL.into(), "ann@example.com".into());
    book.save(&first).unwrap();
    let mut again = Account::new(ID, "Test server", std::slice::from_ref(&first));
    again.state = AccountState::Connected;
    again.facts.insert(EMAIL.into(), "Ann@example.com".into());
    book.save(&again).unwrap();
    let mut shell = Shell::new(helios_panels(), None);
    shell.add_import_connector(Arc::new(OnePerAccount));
    shell.set_import_accounts(book, Arc::new(MemorySecrets::default()));
    let mut h = headless::harness(shell, vec2(1280.0, 800.0));
    h.run();
    keep_sources(&mut h);
    run(&mut h, "library.importWindow", Value::Null, Origin::User).unwrap();
    until(&mut h, "Add…", |h| shown(h, "Add…"));
    let add = |h: &mut Harness<'_, Shell>, account: &str, name: &str| {
        h.state_mut()
            .add_import_source(&json!({ "connector": ID, "account": account, "name": name }))
    };
    add(&mut h, &first.id, "Holidays").expect("the first source");
    for account in [&first.id, &again.id] {
        let e = add(&mut h, account, "Family").unwrap_err();
        assert!(
            e.contains("already has a source") && e.contains("Holidays"),
            "{e}"
        );
    }
    assert_eq!(h.state().import_sources().len(), 1);
    // The wizard: the account picked says it has its source, Next waits,
    // and "Open that source" closes the wizard on it.
    click(&mut h, "Add…");
    until(&mut h, "the kinds", |h| shown(h, "Test server"));
    click(&mut h, "Test server");
    click(&mut h, "Next");
    until(&mut h, "the accounts", |h| {
        h.query_all_by_label("Test server — Ann@example.com")
            .next()
            .is_some()
    });
    click(&mut h, "Test server — Ann@example.com");
    until(&mut h, "the source already there", |h| {
        shown(
            h,
            "This account already has a source, Holidays: one source per account is enough.",
        )
    });
    assert!(
        h.query_all_by_label("Next")
            .next()
            .is_some_and(|n| n.accesskit_node().is_disabled()),
        "Next waits"
    );
    click(&mut h, "Open that source");
    until(&mut h, "the wizard closed", |h| {
        !h.state().import_wizard_open()
    });
    assert_eq!(h.state().import_sources().len(), 1);
}

/// The sources' document as kept, shared with the test.
type KeptText = std::rc::Rc<std::cell::RefCell<Option<String>>>;

/// What [`signed_in_twice`] sets up: the shell, the accounts, their
/// secrets, the sources' document, the older and newer account.
type SignedInTwice = (
    Shell,
    Arc<MemoryAccounts>,
    Arc<MemorySecrets>,
    KeptText,
    [helios_connect::account::Account; 2],
);

/// Two accounts of one connector signed in as one address, each with a
/// source: what `merge_duplicate_accounts` is given.
fn signed_in_twice(provider: Arc<dyn helios_connect::ConnectorProvider>) -> SignedInTwice {
    use helios_connect::account::{Account, EMAIL};
    let book = Arc::new(MemoryAccounts::default());
    let secrets = Arc::new(MemorySecrets::default());
    let mut old = Account::new(ID, "Test server", &[]);
    old.facts.insert(EMAIL.into(), "ann@example.com".into());
    old.secrets.push("refresh_token".into());
    old.last_used = Some(100);
    let mut new = Account::new(ID, "Test server", std::slice::from_ref(&old));
    new.facts.insert(EMAIL.into(), "Ann@example.com".into());
    new.secrets.push("refresh_token".into());
    new.last_used = Some(200);
    for a in [&old, &new] {
        book.save(a).unwrap();
        secrets.set(&a.id, "refresh_token", &a.id).unwrap();
    }
    let mut shell = Shell::new(helios_panels(), None);
    shell.add_import_connector(provider);
    shell.set_import_accounts(book.clone(), secrets.clone());
    let text = format!(
        "[[source]]\nconnector = \"{ID}\"\nname = \"Old\"\naccount = \"{}\"\n\n\
         [[source]]\nconnector = \"{ID}\"\nname = \"New\"\naccount = \"{}\"\n",
        old.id, new.id
    );
    let kept = std::rc::Rc::new(std::cell::RefCell::new(Some(text)));
    let (read, write) = (kept.clone(), kept.clone());
    shell.keep_import_sources_with(
        Box::new(move || Ok(read.borrow().clone())),
        Box::new(move |text| {
            *write.borrow_mut() = Some(text.to_string());
            Ok(())
        }),
    );
    (shell, book, secrets, kept, [old, new])
}

/// Accounts saved twice on one identity, for a connector taking one
/// source per account, are merged once: the account used last stays with
/// the source of the most recently used, the other's imports move to it
/// (the library step), the other account is forgotten and its secret
/// deleted. Merged again, nothing changes.
#[test]
fn accounts_signed_in_twice_are_merged_once_keeping_their_imports() {
    let (mut shell, book, secrets, kept, [old, new]) = signed_in_twice(Arc::new(OnePerAccount));
    assert_eq!(shell.import_sources().len(), 2);
    let moved = std::cell::RefCell::new(Vec::new());
    let library = |from: &helios_connect::SourceRef, to: &helios_connect::SourceRef| {
        moved.borrow_mut().push((from.id.clone(), to.id.clone()));
        Ok(3)
    };
    assert_eq!(shell.merge_duplicate_accounts(&library), 1);
    assert_eq!(*moved.borrow(), [(old.id.clone(), new.id.clone())]);
    let ids: Vec<String> = book.accounts().unwrap().into_iter().map(|a| a.id).collect();
    assert_eq!(ids, std::slice::from_ref(&new.id));
    assert_eq!(secrets.get(&old.id, "refresh_token").unwrap(), None);
    assert_eq!(
        secrets.get(&new.id, "refresh_token").unwrap().as_deref(),
        Some(new.id.as_str()),
        "the kept account's secret stays"
    );
    let sources = shell.import_sources();
    assert_eq!(sources.len(), 1, "{sources:?}");
    assert_eq!(sources[0].name.as_deref(), Some("New"), "the most recent");
    assert_eq!(sources[0].account.as_deref(), Some(new.id.as_str()));
    let text = kept.borrow().clone().unwrap();
    assert!(!text.contains(&old.id), "{text}");
    // Once is enough.
    assert_eq!(shell.merge_duplicate_accounts(&library), 0);
    assert_eq!(moved.borrow().len(), 1);
    assert_eq!(shell.import_sources(), sources);
}

/// A connector that takes several sources per account keeps its accounts
/// and sources, even signed in twice as one address.
#[test]
fn accounts_signed_in_twice_stay_when_the_connector_takes_several_sources() {
    let (mut shell, book, secrets, _kept, [old, _new]) = signed_in_twice(Arc::new(FakeProvider));
    let library = |_: &helios_connect::SourceRef,
                   _: &helios_connect::SourceRef|
     -> Result<usize, String> { panic!("nothing to move") };
    assert_eq!(shell.merge_duplicate_accounts(&library), 0);
    assert_eq!(book.accounts().unwrap().len(), 2);
    assert!(secrets.get(&old.id, "refresh_token").unwrap().is_some());
    assert_eq!(shell.import_sources().len(), 2);
}

/// The accounts' screens, as `tests/snapshots/accounts-*.png` keep them
/// (regenerated by the box's `gui-snapshots` job with `test=accounts`):
/// the Detail column's account part connected (choose photos), waiting
/// for the service's page, refused, and the connection dialog's form.
#[test]
fn accounts_snapshots() {
    let mut results = egui_kittest::SnapshotResults::new();
    let (mut h, ..) = picking_world(None);
    h.run_steps(4);
    results.add(h.try_window_shot("accounts-choose-pop-dark-1x", "Import photos"));

    let (mut h, ..) = picking_world_with(None, End::Wait, AccountState::Connected);
    until(&mut h, CHOOSE, |h| shown(h, CHOOSE));
    h.get_by_label(CHOOSE).click();
    until(&mut h, "the status line", |h| shown(h, "Copy the link"));
    // The spinner repaints for ever: a few frames, not a settled run.
    h.run_steps(4);
    results.add(h.try_window_shot("accounts-waiting-pop-dark-1x", "Import photos"));

    let needs = AccountState::NeedsAttention {
        step: None,
        why: "refused".into(),
        refused: true,
    };
    let (mut h, ..) = picking_world_with(None, End::Done, needs);
    until(&mut h, "refused said", |h| {
        shown(h, "Reconnect ann@example.org")
    });
    h.run_steps(4);
    results.add(h.try_window_shot("accounts-refused-pop-dark-1x", "Import photos"));

    let (_world, mut h) = world();
    run(&mut h, "library.importWindow", Value::Null, Origin::User).unwrap();
    until(&mut h, "Add…", |h| shown(h, "Add…"));
    h.get_by_label("Add…").click();
    until(&mut h, "the connectors offered", |h| {
        shown(h, "Test server")
    });
    h.get_by_label("Test server").click();
    h.run_steps(2);
    h.get_by_label("Next").click();
    until(&mut h, "the account step", |h| {
        shown(h, "Sign in to an account…")
    });
    h.get_by_label("Sign in to an account…").click();
    until(&mut h, "the dialog's form", |h| {
        shown(h, "Server") && shown(h, "Connect Test server")
    });
    h.run_steps(4);
    results.add(h.try_window_shot("accounts-connect-form-pop-dark-1x", "Import photos"));
}

/// Every Sources item drawn selected (accesskit's toggled state, which
/// egui-pop's places panel sets from the same flag it paints the selected
/// fill from), by label.
pub fn selected_items(h: &Harness<'_, Shell>) -> Vec<String> {
    h.query_all(egui_kittest::kittest::by().predicate(|n| {
        n.toggled() == Some(egui::accesskit::Toggled::True) && n.description().is_some()
    }))
    .filter_map(|n| n.accesskit_node().label())
    .collect()
}

/// An account clicked in Sources is drawn selected, with the keyboard on
/// it as well: the selected fill under the focus outline, never the
/// outline alone (the snapshot `accounts-choose` showed only a hover
/// border).
#[test]
fn an_account_clicked_then_focused_is_drawn_selected() {
    let (mut h, ..) = picking_world(None);
    h.run_steps(4);
    let row = h.get_by_role_and_label(egui::accesskit::Role::Button, "ann@example.org");
    let all: Vec<_> = h
        .query_all_by_label_contains("ann@example.org")
        .map(|n| {
            (
                n.accesskit_node().label(),
                n.accesskit_node().role(),
                n.accesskit_node().toggled(),
                n.is_focused(),
            )
        })
        .collect();
    assert_eq!(
        row.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True),
        "the account clicked is selected: {all:?}; selected {:?}",
        selected_items(&h)
    );
    row.focus();
    h.run_steps(3);
    let row = h.get_by_role_and_label(egui::accesskit::Role::Button, "ann@example.org");
    assert!(row.is_focused());
    assert_eq!(
        row.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True),
        "focused, still selected"
    );
    // Painted so: the row's inside (at its end, mid-height, clear of its
    // border, its text and its pin) is the selected fill, not the
    // column's background just left of the row.
    let rect = row.rect();
    let image = h.render().expect("a painted frame");
    let ppp = h.ctx.pixels_per_point();
    let px = |x: f32, y: f32| image.get_pixel((x * ppp) as u32, (y * ppp) as u32).0;
    let (inside, outside) = (
        px(rect.right() - 2.5, rect.center().y),
        px(rect.left() - 3.0, rect.center().y),
    );
    let apart = inside
        .iter()
        .zip(outside.iter())
        .take(3)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap_or(0);
    assert!(
        apart > 24,
        "the selected fill under the focus outline: inside {inside:?}, outside {outside:?}"
    );
}
