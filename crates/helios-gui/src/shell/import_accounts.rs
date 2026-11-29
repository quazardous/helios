//! The import window's accounts (`docs/design/import-connectors.md`,
//! sections 2.4.1 and 8.2): the Sources column lists the accounts of the
//! connectors that declare a connection process, each with its state
//! (connected, connecting, needs attention, not connected), and the "Add
//! a source…" wizard offers those connectors. Signing in there, or
//! "Reconnect" on an account, runs its declared steps through the one generic flow
//! ([`helios_connect::connect::Session`]), shown in a dialog of the
//! window: a form's fields, a spinner while a step works, the page the
//! browser was opened on, the reason a step failed.
//!
//! A page for the browser (an OAuth consent, the service's page where
//! photos are chosen) is opened the moment the step asks for it, from the
//! step's own thread, through the platform's opener ([`system_opener`])
//! on a thread of its own: never at the end of a frame, so it does not
//! wait for the window's next frame or hold the window while the opener
//! runs. The link is shown, to copy, and to open again.
//!
//! An account whose connector lets the person choose photos in the
//! service's own page (Google Photos) is shown once in the Sources column,
//! under Services, and the Detail column's connector section shows it
//! with one header line and its menu, then the one primary action of
//! where it stands
//! ([`choose_ui`]): connect, choose photos, the wait for the service's
//! page as a status line with Cancel (never a dialog), or one plain
//! sentence and one action when something went wrong. The photos chosen
//! fill the ordinary grid in the middle ([`super::import_chosen`]),
//! "Choose more…" then in the header line. Nothing asks for a folder: the
//! photos are downloaded into the source's `download` folder, shown
//! pre-filled in its Parameters (else into the Detail column's Into).
//!
//! Settings > Accounts lists the same accounts through the commands of
//! [`super::accounts_admin`].
//!
//! A connector served by a plugin that still lacks some of the
//! capabilities it declares asks for them first, in a consent dialog
//! ([`consent_dialog`]): each capability with the reason the plugin's
//! manifest gives, Allow (granted, kept, the action run again) or Don't
//! allow (nothing runs).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use egui_pop::core::icon::Icon;
use egui_pop::core::input::Input;
use egui_pop::core::overlay::{self, Kind as OverlayKind, OverlaySpec};
use egui_pop::core::progress::Spinner;
use egui_pop::core::tooltip::TooltipExt as _;
use egui_pop::core::ui::{Grid, Space, TextRole, Tone, Track, UiPop as _};
use egui_pop::model::field::FieldState;
use helios_connect::Text;
use helios_connect::account::{Account, AccountBook, AccountState, MemorySecrets, Secrets};
use helios_connect::connect::{Context, FieldKind, Session, Status, WebSteps};
use helios_core::Message;
use helios_ui::Action;

use super::import_window::Texts;
use crate::import_scan::Connectors;

/// What the window keeps of the accounts.
pub(crate) struct Accounts {
    /// Where accounts are kept: the library's vault; none without a
    /// library (the accounts are not shown).
    pub(crate) book: Option<Arc<dyn AccountBook>>,
    /// Where their secrets go: the system keyring on the desktop.
    pub(crate) secrets: Arc<dyn Secrets>,
    /// How the steps that reach a service run (`oauth`).
    pub(crate) web: Option<Arc<dyn WebSteps>>,
    /// The accounts as last read.
    listed: Vec<Account>,
    /// Reads them off the interface's thread: the vault may be held by
    /// another writer, and a frame never waits for it.
    reader: Reader,
    /// Asks the window for a pass: an answer came after its frame.
    pub(crate) wake: Option<Wake>,
    /// The connection running, shown in the window's dialog.
    pub(crate) connecting: Option<Connecting>,
    /// The same session, for the commands that read and answer it off
    /// the window (`import.connection`).
    pub(crate) current: Current,
    /// The connectors' names, by id, for Settings > Accounts.
    pub(crate) labels: Labels,
    /// The connectors signing in through OAuth, with their manifest's
    /// client id, for Settings > Accounts' own clients.
    pub(crate) oauth: OauthConnectors,
    /// The connectors whose sign-in asks who the account is (the `email`
    /// scope): their accounts are shown with their address, and one signed
    /// in before has "Reconnect to see the account".
    pub(crate) identity: IdentityConnectors,
    /// The photos being chosen in the service's page ("Choose photos
    /// in Google Photos…"), shown in the Contents column.
    pub(crate) picking: Option<Picking>,
    /// The photos chosen, by account, until the footer's Import takes
    /// them: they fill the Contents column's grid.
    pub(crate) chosen: Chosen,
    /// The pickings whose pages are still being listed, by account: the
    /// photos listed so far and the listing's cancel.
    pub(crate) listing: PickListing,
    /// How the chosen items are imported:
    /// `helios_library::fetch::import_remote` over the library, set by
    /// the desktop; none: choosing photos is not offered.
    pub(crate) import: Option<ImportRemote>,
    /// Which chosen items the Library holds already, asked off the
    /// interface's thread as they come; none: none is marked.
    pub(crate) known: Option<KnownRemote>,
    /// The library folder copies go to when Into names none, read off the
    /// interface's thread; none: never looked at.
    pub(crate) library: Option<Arc<dyn LibraryFolder>>,
    /// The plugins installed: a connector of theirs asks for the
    /// capabilities its plugin lacks before it runs.
    pub(crate) plugins: Option<Arc<helios_plugin::Broker>>,
    /// The consent asked, shown in the window's dialog.
    pub(crate) consent: Option<Consent>,
    /// How a page is opened in the system browser.
    pub(crate) opener: Opener,
}

/// Opens a page in the system browser; returns at once (the opening
/// runs on a thread of its own).
pub type Opener = Arc<dyn Fn(&str) + Send + Sync>;

/// The platform's own opener: `xdg-open` (the desktop portal inside a
/// sandbox) on Linux, `open` on macOS, `ShellExecute` on Windows, run on a
/// thread of its own so that the caller never waits on it.
pub(crate) fn system_opener() -> Opener {
    Arc::new(|url: &str| {
        let url = url.to_owned();
        let spawned = std::thread::Builder::new()
            .name("open in browser".into())
            .spawn(move || {
                if let Err(e) = open::that_detached(&url) {
                    log::warn!("cannot open the browser: {e}");
                }
            });
        if let Err(e) = spawned {
            log::warn!("cannot open the browser: {e}");
        }
    })
}

/// Asks the import window for a pass, from any thread.
pub(crate) type Wake = Arc<dyn Fn() + Send + Sync>;

/// How long a frame waits for the accounts' read before it shows them as
/// last read (the read's answer then asks for a pass of its own).
const READ_WAIT: Duration = Duration::from_millis(30);

/// How long looking up a plugin's consent waits before the action is held
/// and the answer awaited at the next passes.
const LOOK_WAIT: Duration = Duration::from_millis(30);

/// A plugin's capabilities asked for before one of its actions runs. The
/// broker's answers (what the plugin lacks, a grant that stops the plugin
/// running) come from a thread of their own: a plugin's lock is held
/// through its handshake, and a grant waits for its stop.
pub(crate) enum Consent {
    /// What the plugin lacks is being looked up; the action is held.
    Looking {
        then: Asked,
        answer: Receiver<Option<Asking>>,
    },
    /// The dialog asks the person.
    Asking(Asking),
    /// Allowed: the capabilities are being granted (the plugin running is
    /// stopped meanwhile); the action runs again once they are.
    Granting {
        then: Asked,
        answer: Receiver<Result<(), String>>,
    },
}

/// What the consent dialog asks.
pub(crate) struct Asking {
    /// The plugin's id.
    plugin: String,
    /// Its name, as shown.
    title: String,
    /// What it lacks, each with its manifest's reason.
    capabilities: Vec<helios_plugin::manifest::CapabilityDecl>,
    /// The action to run again once allowed.
    then: Asked,
    /// The person said no: the calm word is shown until closed.
    declined: bool,
}

/// The accounts' read, on a thread of its own: each pass asks for one,
/// and waits for it at most [`READ_WAIT`].
#[derive(Default)]
struct Reader {
    shared: Arc<(Mutex<Read>, Condvar)>,
    started: bool,
}

#[derive(Default)]
struct Read {
    /// Where the accounts are read from.
    book: Option<Arc<dyn AccountBook>>,
    /// The reads asked, and the last one answered.
    asked: u64,
    done: u64,
    /// The accounts the last read found.
    list: Vec<Account>,
    /// Asks the window for a pass.
    wake: Option<Wake>,
    /// A pass stopped waiting for the read going: its answer asks for a
    /// pass of its own.
    late: bool,
    /// The window is gone: the thread ends.
    stop: bool,
}

impl Reader {
    /// The accounts in `book`, read again unless a read already runs late:
    /// as read within [`READ_WAIT`], else as last read.
    fn read(&mut self, book: &Arc<dyn AccountBook>, wake: Option<&Wake>) -> Vec<Account> {
        let (lock, ready) = &*self.shared;
        let mut read = lock.lock().unwrap_or_else(PoisonError::into_inner);
        read.book = Some(book.clone());
        read.wake = wake.cloned();
        if read.late {
            return read.list.clone();
        }
        if !self.started {
            self.started = true;
            let shared = self.shared.clone();
            let spawned = std::thread::Builder::new()
                .name("import-accounts".into())
                .spawn(move || read_accounts(&shared));
            if let Err(e) = spawned {
                log::warn!("import accounts: {e}");
                return read.list.clone();
            }
        }
        read.asked += 1;
        let asked = read.asked;
        ready.notify_all();
        let deadline = Instant::now() + READ_WAIT;
        while read.done < asked {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                read.late = true;
                break;
            }
            read = ready
                .wait_timeout(read, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        read.list.clone()
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let (lock, ready) = &*self.shared;
        lock.lock().unwrap_or_else(PoisonError::into_inner).stop = true;
        ready.notify_all();
    }
}

/// The reading thread: reads the accounts each time a pass asks (the asks
/// that came during a read answered by the next one), never holding the
/// shared state while the vault is read.
fn read_accounts(shared: &(Mutex<Read>, Condvar)) {
    let (lock, ready) = shared;
    loop {
        let (book, asked) = {
            let mut read = lock.lock().unwrap_or_else(PoisonError::into_inner);
            while read.done == read.asked && !read.stop {
                read = ready.wait(read).unwrap_or_else(PoisonError::into_inner);
            }
            if read.stop {
                return;
            }
            (read.book.clone(), read.asked)
        };
        let found = book.map(|b| b.accounts());
        let late = {
            let mut read = lock.lock().unwrap_or_else(PoisonError::into_inner);
            read.done = asked;
            match found {
                Some(Ok(list)) => read.list = list,
                Some(Err(e)) => log::warn!("import accounts: {e}"),
                None => {}
            }
            ready.notify_all();
            std::mem::take(&mut read.late)
                .then(|| read.wake.clone())
                .flatten()
        };
        if let Some(wake) = late {
            wake();
        }
    }
}

/// The photos chosen under an account that the footer's Import takes.
pub struct RemoteImport {
    /// The connector whose page they were chosen in, its picking still
    /// open: it fetches them.
    pub connector: Arc<dyn helios_connect::Connector>,
    pub source: helios_connect::SourceRef,
    pub items: Vec<helios_connect::Item>,
    /// The import's choices, as `library.import` takes them (`copy`,
    /// `into`, `layout`, `rename`, `duplicates`, `darktable`).
    pub args: serde_json::Value,
}

/// Imports photos chosen under an account, as a card's import runs: a
/// job, each item's line given to `emit`; the import's report, its
/// changes in it, when it ends (its end is said by the window, once for
/// all its batches, through `import.ended`). Run off the interface's
/// thread; the items are copied into the choices' `into`, else into the
/// library folder.
pub type ImportRemote = Arc<
    dyn Fn(
            RemoteImport,
            &mut dyn FnMut(&serde_json::Value),
        ) -> Result<helios_library::import::Report, String>
        + Send
        + Sync,
>;

/// Which of the items listed under a source the Library holds already
/// (`helios_library::fetch::in_library` on the desktop), one answer per
/// item. Run off the interface's thread.
pub type KnownRemote =
    Arc<dyn Fn(&helios_connect::SourceRef, &[helios_connect::Item]) -> Vec<bool> + Send + Sync>;

/// The photos one visit to the service's page chose: listed, not
/// fetched; its connector keeps the page's session until they are
/// imported or given up.
pub(crate) struct Batch {
    pub(crate) connector: Arc<dyn helios_connect::Connector>,
    pub(crate) source: helios_connect::SourceRef,
    pub(crate) items: Vec<helios_connect::Item>,
    /// Each item already in the Library.
    pub(crate) known: Vec<bool>,
}

/// The photos chosen, by account, each visit to the page a batch.
pub(crate) type Chosen = Arc<Mutex<BTreeMap<String, Vec<Arc<Batch>>>>>;

/// The pickings still listing their pages, by account: how many photos
/// are listed so far, and the cancel that stops the listing.
pub(crate) type PickListing = Arc<Mutex<BTreeMap<String, (usize, helios_connect::Cancel)>>>;

/// Ends the pickings of `batches` (the service forgets their sessions),
/// on a thread of its own: each is a request to the service.
pub(crate) fn end_picks(batches: Vec<Arc<Batch>>) {
    if batches.is_empty() {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("end-picks".into())
        .spawn(move || {
            for b in batches {
                if let Err(e) = b.connector.end_pick() {
                    log::debug!("import accounts: end of a picking: {e:?}");
                }
            }
        });
    if let Err(e) = spawned {
        log::warn!("import accounts: {e}");
    }
}

/// The library folder (`helios_library::import::library_root` on the
/// desktop), which the health check's fix sets.
pub trait LibraryFolder: Send + Sync {
    /// The library folder, if one is known.
    fn get(&self) -> Result<Option<PathBuf>, String>;
    /// Remembers `dir` as the library folder.
    fn set(&self, dir: &Path) -> Result<(), String>;
    /// Whether the library keeps a camera's default camera look: the
    /// import window's Choices then offer to apply it.
    fn has_camera_looks(&self) -> bool {
        false
    }
}

/// How long the service's page is waited for at most.
const PICK_WAIT: std::time::Duration = std::time::Duration::from_mins(30);

/// Where choosing photos stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PickStatus {
    /// Opening the service's page.
    Starting,
    /// Waiting for the person, in the browser opened on `url`.
    Browser {
        url: String,
    },
    /// Photos chosen: they fill the grid, until the footer's Import.
    Chosen,
    /// Nothing chosen before the deadline.
    Nothing,
    /// The service's page closed or ran out (or the service forgot it)
    /// before the person was done: it is opened again.
    Expired,
    /// The service refused the sign-in: the account needs a reconnection.
    SignIn,
    /// The service could not be reached, or answered an error.
    Unreachable(String),
    Cancelled,
}

impl PickStatus {
    /// Writes how a picking from a source of kind `kind` ended to the log
    /// file: `info` for an outcome, `warn` for a failure; nothing for a
    /// step.
    fn log(&self, kind: &str) {
        match self {
            PickStatus::Chosen => log::info!("picking from {kind}: photos chosen"),
            PickStatus::Nothing => log::info!("picking from {kind}: nothing picked in time"),
            PickStatus::Cancelled => log::info!("picking from {kind}: cancelled"),
            PickStatus::Expired => {
                log::warn!("picking from {kind}: the session expired before it was done");
            }
            PickStatus::SignIn => log::warn!("picking from {kind}: the source refused the sign-in"),
            PickStatus::Unreachable(why) => {
                log::warn!("picking from {kind}: the source could not be reached: {why}");
            }
            PickStatus::Starting | PickStatus::Browser { .. } => {}
        }
    }
}

/// Photos being chosen in the service's page.
pub(crate) struct Picking {
    /// The account the photos are chosen from.
    account: String,
    status: Arc<Mutex<PickStatus>>,
    cancel: helios_connect::Cancel,
}

impl Picking {
    pub(crate) fn status(&self) -> PickStatus {
        self.status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// The connection running, shared with the commands.
pub(crate) type Current = Arc<Mutex<Option<Arc<Session>>>>;
/// The connectors' names, by id.
pub(crate) type Labels = Arc<Mutex<BTreeMap<String, Text>>>;
/// The connectors with an `oauth` step, by id, with their manifest's
/// client id.
pub(crate) type OauthConnectors = Arc<Mutex<BTreeMap<String, Option<String>>>>;
/// The connectors whose sign-in asks the account's address, by id.
pub(crate) type IdentityConnectors = Arc<Mutex<std::collections::BTreeSet<String>>>;

impl Default for Accounts {
    fn default() -> Self {
        Self {
            book: None,
            secrets: Arc::new(MemorySecrets::default()),
            web: None,
            listed: Vec::new(),
            reader: Reader::default(),
            wake: None,
            connecting: None,
            current: Current::default(),
            labels: Labels::default(),
            oauth: OauthConnectors::default(),
            identity: IdentityConnectors::default(),
            picking: None,
            chosen: Chosen::default(),
            listing: PickListing::default(),
            import: None,
            known: None,
            library: None,
            plugins: None,
            consent: None,
            opener: system_opener(),
        }
    }
}

/// A connection running.
pub(crate) struct Connecting {
    pub(crate) session: Arc<Session>,
    /// The connector's name, as shown.
    label: String,
    /// The form's values as typed, by field.
    values: BTreeMap<String, String>,
    /// The form step the values are for.
    form: Option<String>,
}

impl Accounts {
    /// An account's name as last read, with its address once known
    /// ("Google Photos — name@example.com").
    pub(crate) fn label_of(&self, id: &str) -> Option<String> {
        self.listed.iter().find(|a| a.id == id).map(Account::shown)
    }

    /// Whether choosing photos is offered on the account `id`: connected,
    /// its connector picks, and the photos have a library to go to.
    pub(crate) fn picks(&self, id: &str, connectors: &Connectors) -> bool {
        self.import.is_some()
            && self.listed.iter().any(|a| {
                a.id == id
                    && matches!(a.state, AccountState::Connected)
                    && connectors
                        .provider(&a.connector)
                        .is_some_and(|p| p.manifest().caps.picks)
            })
    }

    /// Whether the account signed in before its connector asked who it
    /// is: one reconnection shows its address.
    pub(crate) fn identity_missing(&self, account: &Account) -> bool {
        let asks = self
            .identity
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&account.connector);
        account.identity_missing(asks)
    }

    /// The accounts, read again off the interface's thread: as the read
    /// finds them when it answers within [`READ_WAIT`], else as last read
    /// (a vault held by another writer never holds a frame; the late
    /// answer asks for a pass).
    /// The accounts as last read, without reading them again.
    pub(crate) fn cached(&self) -> &[Account] {
        &self.listed
    }

    pub(crate) fn listed(&mut self) -> &[Account] {
        let _stall = crate::stall::section("import window: the accounts read");
        if let Some(book) = &self.book {
            self.listed = self.reader.read(book, self.wake.as_ref());
        }
        &self.listed
    }

    /// Starts connecting: a new account of `connector`, or the account
    /// `account` again (from the step that failed when it needs
    /// attention).
    pub(crate) fn connect(
        &mut self,
        connectors: &Connectors,
        connector: &str,
        account: Option<&str>,
        texts: Option<&Texts>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<(), String> {
        let book = self.book.clone().ok_or("accounts need a library open")?;
        let provider = connectors
            .provider(connector)
            .ok_or_else(|| format!("no source of kind {connector}"))?;
        let manifest = provider.manifest();
        if manifest.connect.is_empty() {
            return Err(format!("{connector} needs no connection"));
        }
        let label = translated(texts, &manifest.label);
        let (account, new) = match account {
            Some(id) => (
                book.account(id)?
                    .ok_or_else(|| format!("no account {id}"))?,
                false,
            ),
            None => (Account::new(connector, &label, &book.accounts()?), true),
        };
        if let Some(c) = self.connecting.take() {
            c.session.cancel();
        }
        let context = Context {
            provider,
            services: connectors.services(),
            book,
            secrets: self.secrets.clone(),
            web: self.web.clone(),
        };
        // The browser opens the moment the session asks for it, from the
        // session's thread: the window's frame is only told to show it.
        let watched: Arc<OnceLock<Weak<Session>>> = Arc::default();
        let look = Arc::new(browser_follower(watched.clone(), self.opener.clone()));
        let then = look.clone();
        let signed = watched.clone();
        let session = Arc::new(Session::start(context, account, new, move || {
            then();
            // Signed in: the imports held for a sign-in go on.
            if signed
                .get()
                .and_then(Weak::upgrade)
                .is_some_and(|s| matches!(s.status(), Status::Connected(_)))
            {
                helios_node_core::promises::signed_in();
            }
            wake();
        }));
        let _ = watched.set(Arc::downgrade(&session));
        // The page asked before the session was watched.
        look();
        *self.current.lock().unwrap_or_else(PoisonError::into_inner) = Some(session.clone());
        self.connecting = Some(Connecting {
            session,
            label,
            values: BTreeMap::new(),
            form: None,
        });
        Ok(())
    }

    /// `import.cancel-picking`, the account `id` signed out or removed
    /// (`crate::account_gone`): its choice of photos under way cancelled
    /// (its thread sees the cancel and ends), its sign-in running given
    /// up, its photos chosen and not imported given up, their pickings
    /// ended.
    pub(crate) fn cancel_for(&mut self, id: &str) {
        if self.picking.as_ref().is_some_and(|p| p.account == id)
            && let Some(p) = self.picking.take()
        {
            p.cancel.cancel();
        }
        if let Some(c) = &self.connecting
            && c.session.account == id
        {
            c.session.cancel();
            self.close();
        }
        let listing = self
            .listing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id);
        if let Some((_, stop)) = listing {
            stop.cancel();
        }
        let chosen = self
            .chosen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id);
        end_picks(chosen.unwrap_or_default());
    }

    /// `import.sources`, the account `id` signed out or removed: the
    /// accounts as last read follow at once (not connected, or gone), so
    /// the window's next pass shows it before the read answers.
    pub(crate) fn follow_gone(&mut self, id: &str, removed: bool) {
        if removed {
            self.listed.retain(|a| a.id != id);
        } else if let Some(a) = self.listed.iter_mut().find(|a| a.id == id) {
            a.state = AccountState::NotConnected;
        }
    }

    /// Starts choosing photos under the account `id` ("Choose photos in
    /// Google Photos…"): the service's page opened in the system browser,
    /// the person waited for (cancellable), what was chosen listed with
    /// the account's chosen photos ([`Accounts::chosen`]), each marked
    /// when the Library holds it; nothing is fetched before the footer's
    /// Import. A sign-in the service refuses leaves the account needing
    /// attention, its Reconnect offered. Where the photos go is never
    /// asked: the footer's Import downloads them into the source's
    /// `download` folder ([`download_folder`]).
    pub(crate) fn pick(
        &mut self,
        connectors: &Connectors,
        id: &str,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<(), String> {
        let book = self.book.clone().ok_or("accounts need a library open")?;
        if self.import.is_none() {
            return Err("no library to import into".into());
        }
        let account = book
            .account(id)?
            .ok_or_else(|| format!("no account {id}"))?;
        let provider = connectors
            .provider(&account.connector)
            .ok_or_else(|| format!("no source of kind {}", account.connector))?;
        let connector: Arc<dyn helios_connect::Connector> = Arc::from(
            provider
                .create(&serde_json::Value::Null, &connectors.services())
                .map_err(|e| helios_connect::connect::said(&e))?,
        );
        if let Some(p) = self.picking.take() {
            p.cancel.cancel();
        }
        let status = Arc::new(Mutex::new(PickStatus::Starting));
        let cancel = helios_connect::Cancel::new();
        let (st, stop, account_ref) = (status.clone(), cancel.clone(), account.account_ref());
        let opener = self.opener.clone();
        let (chosen, known_of, account_id, listing) = (
            self.chosen.clone(),
            self.known.clone(),
            account.id.clone(),
            self.listing.clone(),
        );
        // The log names the source's kind, not the account (an address).
        let kind = account.connector.clone();
        let wake = Arc::new(wake);
        let wake_listing = {
            let wake = wake.clone();
            move || wake()
        };
        let set = move |s: PickStatus| {
            *st.lock().unwrap_or_else(PoisonError::into_inner) = s;
            wake();
        };
        std::thread::spawn(move || {
            use helios_connect::ConnectorError;
            let deadline = std::time::Instant::now() + PICK_WAIT;
            // Each time a page of its own, opened at once: it waits for
            // nobody, it runs out.
            let opened = |url: &str| {
                opener(url);
                set(PickStatus::Browser {
                    url: url.to_owned(),
                });
            };
            // Each page of what was chosen joins the grid as it is
            // listed; the picking's end waits for the listing and for
            // every page still chosen (`HeldPick`), so an import of the
            // first pages cuts neither the rest nor their import.
            let held = Arc::new(super::import_pick_listing::HeldPick::new(
                connector,
                chosen.clone(),
            ));
            let batch_connector: Arc<dyn helios_connect::Connector> = held.clone();
            let mut given = 0usize;
            let mut page = |source: &helios_connect::SourceRef,
                            items: Vec<helios_connect::Item>,
                            last: bool| {
                if stop.is_cancelled() {
                    return;
                }
                // Chosen again: listed once, as first chosen.
                let before: std::collections::HashSet<helios_connect::ItemId> = chosen
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get(&account_id)
                    .into_iter()
                    .flatten()
                    .filter(|b| b.source.id == source.id)
                    .flat_map(|b| b.items.iter().map(|i| i.id.clone()))
                    .collect();
                let items: Vec<_> = items
                    .into_iter()
                    .filter(|i| !before.contains(&i.id))
                    .collect();
                {
                    let mut listing = listing.lock().unwrap_or_else(PoisonError::into_inner);
                    if last {
                        listing.remove(&account_id);
                    } else {
                        listing
                            .entry(account_id.clone())
                            .or_insert_with(|| (0, stop.clone()))
                            .0 += items.len();
                    }
                }
                if items.is_empty() {
                    wake_listing();
                } else {
                    given += items.len();
                    let known = known_of
                        .as_ref()
                        .map_or_else(|| vec![false; items.len()], |k| k(source, &items));
                    chosen
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .entry(account_id.clone())
                        .or_default()
                        .push(Arc::new(Batch {
                            connector: batch_connector.clone(),
                            source: source.clone(),
                            items,
                            known,
                        }));
                    // The grid shows the photos from the first page on.
                    set(PickStatus::Chosen);
                }
            };
            let listed = helios_plugin::source::pick_and_stream(
                held.as_ref(),
                &account_ref,
                deadline,
                &stop,
                &opened,
                &mut page,
            );
            listing
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&account_id);
            if given == 0 {
                // Nothing to import: the service forgets the picking.
                let _ = helios_connect::Connector::end_pick(held.as_ref());
            }
            held.listed();
            let end = match listed {
                Ok(true) if given > 0 => PickStatus::Chosen,
                Ok(_) => PickStatus::Nothing,
                // Pages shown before the failure stay chosen, to import.
                Err(e) if given > 0 => {
                    log::warn!(
                        "picking from {kind}: the listing stopped after {given} photos: {}",
                        helios_connect::connect::said(&e)
                    );
                    PickStatus::Chosen
                }
                Err(ConnectorError::Expired | ConnectorError::Gone) => PickStatus::Expired,
                Err(ConnectorError::Cancelled) => PickStatus::Cancelled,
                Err(ConnectorError::AuthNeeded) => {
                    let why = "the source refused the sign-in: reconnect";
                    if let Err(e) = helios_connect::account::needs_attention(
                        book.as_ref(),
                        &account_ref.id,
                        why,
                    ) {
                        log::warn!("import accounts: {e}");
                    }
                    PickStatus::SignIn
                }
                Err(e) => PickStatus::Unreachable(helios_connect::connect::said(&e)),
            };
            end.log(&kind);
            set(end);
        });
        self.picking = Some(Picking {
            account: account.id,
            status,
            cancel,
        });
        Ok(())
    }

    /// The connector an action is for: its own, or its account's.
    fn connector_of(&mut self, asked: &Asked) -> Option<String> {
        match asked {
            Asked::Add(connector) => Some(connector.clone()),
            Asked::Reconnect(id) | Asked::Pick(id) => self
                .listed()
                .iter()
                .find(|a| &a.id == id)
                .map(|a| a.connector.clone()),
            Asked::Manage => None,
        }
    }

    /// Whether `asked` waits for the person's consent: its connector's
    /// plugin lacks capabilities it declares, so the consent dialog asks
    /// for them and the action is held until Allow. The plugin's id when
    /// it waits.
    ///
    /// The broker is asked on a thread of its own (a plugin's lock is held
    /// through its handshake): an answer within [`LOOK_WAIT`] is used at
    /// once; a later one holds the action until it comes, and the window's
    /// pass then asks or runs it ([`consent_dialog`]).
    pub(crate) fn ask_consent(&mut self, asked: &Asked) -> Option<String> {
        let _stall = crate::stall::section("import window: a plugin's consent looked up");
        let broker = self.plugins.clone()?;
        let connector = self.connector_of(asked)?;
        let plugin = plugin_serving(&broker, &connector)?;
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let (then, wake) = (asked.clone(), self.wake.clone());
        let spawned = std::thread::Builder::new()
            .name("plugin-consent".into())
            .spawn(move || {
                let asking = look_up(&broker, &connector, then);
                let _ = tx.send(asking);
                if let Some(wake) = wake {
                    wake();
                }
            });
        if let Err(e) = spawned {
            log::warn!("plugin consent: {e}");
            return None;
        }
        match rx.recv_timeout(LOOK_WAIT) {
            Ok(Some(asking)) => {
                let plugin = asking.plugin.clone();
                self.consent = Some(Consent::Asking(asking));
                Some(plugin)
            }
            Ok(None) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => None,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                self.consent = Some(Consent::Looking {
                    then: asked.clone(),
                    answer: rx,
                });
                Some(plugin)
            }
        }
    }

    /// The person allowed the consent asked: its capabilities granted
    /// (and kept, by the broker's keeper) on a thread of their own, as a
    /// grant stops the plugin running and waits for it; the action held
    /// runs once they are ([`consent_dialog`]).
    fn allow(&mut self) {
        let _stall = crate::stall::section("import window: a plugin's capabilities granted");
        let Some(Consent::Asking(asking)) = self.consent.take() else {
            return;
        };
        let Some(broker) = self.plugins.clone() else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let wake = self.wake.clone();
        let Asking {
            plugin,
            capabilities,
            then,
            ..
        } = asking;
        let spawned = std::thread::Builder::new()
            .name("plugin-grant".into())
            .spawn(move || {
                let granted = capabilities
                    .iter()
                    .try_for_each(|c| broker.grant(&plugin, &c.name));
                let _ = tx.send(granted);
                if let Some(wake) = wake {
                    wake();
                }
            });
        match spawned {
            Ok(_) => {
                self.consent = Some(Consent::Granting { then, answer: rx });
            }
            Err(e) => log::warn!("plugin consent: {e}"),
        }
    }

    /// The broker's answer to the consent going, when it came: the action
    /// to run (nothing lacking, or granted), else nothing; the dialog asks
    /// when the plugin lacks something.
    fn follow_consent(&mut self) -> Option<Asked> {
        let (ran, next) = match self.consent.take()? {
            Consent::Looking { then, answer } => match answer.try_recv() {
                Ok(Some(asking)) => (None, Some(Consent::Asking(asking))),
                Ok(None) | Err(TryRecvError::Disconnected) => (Some(then), None),
                Err(TryRecvError::Empty) => (None, Some(Consent::Looking { then, answer })),
            },
            Consent::Granting { then, answer } => match answer.try_recv() {
                Ok(Ok(())) => (Some(then), None),
                Ok(Err(e)) => {
                    log::warn!("plugin consent: {e}");
                    (None, None)
                }
                Err(TryRecvError::Disconnected) => (None, None),
                Err(TryRecvError::Empty) => (None, Some(Consent::Granting { then, answer })),
            },
            asking @ Consent::Asking(_) => (None, Some(asking)),
        };
        self.consent = next;
        ran
    }

    /// The import window closed: the connection running gives up (its
    /// session's thread sees the cancel and ends on its own, never
    /// joined) and its dialog is gone; the photos chosen and not imported
    /// are given up, their pickings ended; a picking goes on, detached.
    pub(crate) fn window_closed(&mut self) {
        if let Some(c) = &self.connecting {
            c.session.cancel();
        }
        self.consent = None;
        self.close();
        // A listing under way stops: its pages would join no window.
        let listing =
            std::mem::take(&mut *self.listing.lock().unwrap_or_else(PoisonError::into_inner));
        for (_, stop) in listing.into_values() {
            stop.cancel();
        }
        let all = std::mem::take(&mut *self.chosen.lock().unwrap_or_else(PoisonError::into_inner));
        end_picks(all.into_values().flatten().collect());
        if self
            .picking
            .as_ref()
            .is_some_and(|p| p.status() == PickStatus::Chosen)
        {
            self.picking = None;
        }
    }

    /// The photos chosen under the account `id`, each visit to the
    /// service's page a batch.
    pub(crate) fn chosen(&self, id: &str) -> Vec<Arc<Batch>> {
        self.chosen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
            .cloned()
            .unwrap_or_default()
    }

    /// The photos chosen under the account `id`, taken for their import.
    pub(crate) fn take_chosen(&mut self, id: &str) -> Vec<Arc<Batch>> {
        if self
            .picking
            .as_ref()
            .is_some_and(|p| p.account == id && p.status() == PickStatus::Chosen)
        {
            self.picking = None;
        }
        self.chosen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id)
            .unwrap_or_default()
    }

    /// Whether the Contents column shows the photos chosen under the
    /// account `id` in the grid: some are chosen, and the service's page
    /// is neither open nor ended in a problem to say.
    pub(crate) fn shows_chosen(&self, id: &str) -> bool {
        let waits = self
            .picking
            .as_ref()
            .filter(|p| p.account == id)
            .is_some_and(|p| {
                !matches!(
                    p.status(),
                    PickStatus::Chosen | PickStatus::Nothing | PickStatus::Cancelled
                )
            });
        !waits
            && self
                .chosen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(id)
                .is_some_and(|b| !b.is_empty())
    }

    /// The session is no longer shown.
    fn close(&mut self) {
        self.connecting = None;
        *self.current.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

/// What a session's wake also does: opens the browser on the page its
/// status asks for, once per page.
fn browser_follower(
    watched: Arc<OnceLock<Weak<Session>>>,
    opener: Opener,
) -> impl Fn() + Send + Sync {
    let opened = Mutex::new(None::<String>);
    move || {
        let Some(session) = watched.get().and_then(Weak::upgrade) else {
            return;
        };
        if let Status::Browser { url, .. } = session.status() {
            let mut last = opened.lock().unwrap_or_else(PoisonError::into_inner);
            if last.as_deref() != Some(url.as_str()) {
                *last = Some(url.clone());
                drop(last);
                opener(&url);
            }
        }
    }
}

/// The page the browser was opened on: its link, to copy, and "Open
/// again" in case the browser did not show it.
fn browser_link(ui: &mut egui::Ui, url: &str, opener: &Opener, t: &dyn Fn(Message) -> String) {
    let mut shown = url.to_owned();
    let name = t(Message::new("gui-connect-link", "Page address"));
    Input::text(&mut shown, &name)
        .state(FieldState::new().read_only())
        .width(ui.available_width())
        .show(ui)
        .response
        .tip(t(Message::new(
            "gui-connect-link-hint",
            "The page's address, to paste in your browser if it did not open.",
        )));
    ui.horizontal(|ui| {
        let again = t(Message::new("gui-connect-open-again", "Open again"));
        if helios_ui::action(ui, Action::Secondary, &again).clicked() {
            opener(url);
        }
        let copy = t(Message::new("gui-connect-copy-link", "Copy link"));
        if helios_ui::action(ui, Action::Secondary, &copy).clicked() {
            ui.ctx().copy_text(url.to_owned());
        }
    });
}

/// What the consent dialog asks before `then`: the capabilities the
/// plugin serving `connector` lacks; nothing when it lacks none (or is
/// not enabled). Takes the plugin's lock: never on the interface's thread.
fn look_up(broker: &helios_plugin::Broker, connector: &str, then: Asked) -> Option<Asking> {
    let plugin = helios_plugin::source::plugin_of(broker, connector)?;
    let capabilities = broker.missing(&plugin).ok()?;
    if capabilities.is_empty() {
        return None;
    }
    let title = broker
        .manifest(&plugin)
        .map_or_else(|| plugin.clone(), |m| m.title().to_owned());
    Some(Asking {
        plugin,
        title,
        capabilities,
        then,
        declined: false,
    })
}

/// The plugin serving `connector`, from the manifests alone (no plugin's
/// lock taken: whether it is enabled is the broker's answer, asked off
/// the interface's thread).
fn plugin_serving(broker: &helios_plugin::Broker, connector: &str) -> Option<String> {
    broker
        .ids()
        .find(|id| {
            id.rsplit('.').next() == Some(connector)
                && broker.manifest(id).is_some_and(|m| {
                    m.services
                        .iter()
                        .any(|s| s == helios_plugin::source::SERVICE)
                })
        })
        .map(String::from)
}

/// A connector's text in the interface's language.
pub(crate) fn translated(texts: Option<&Texts>, text: &Text) -> String {
    match texts {
        Some(t) => t(Message::new(&text.key, &text.en)),
        None => text.en.clone(),
    }
}

/// An account's state, as the Sources column and Settings > Accounts
/// say it.
pub(crate) fn state_text(state: &AccountState) -> Message {
    match state {
        AccountState::NotConnected => Message::new("gui-account-not-connected", "not connected"),
        AccountState::Connecting { .. } => Message::new("gui-account-connecting", "connecting…"),
        AccountState::Connected => Message::new("gui-account-connected", "connected"),
        AccountState::NeedsAttention { .. } => {
            Message::new("gui-account-needs-attention", "needs attention")
        }
    }
}

/// What the accounts' part of the Sources column, or an account's menu,
/// asked.
#[derive(Clone, Debug)]
pub(crate) enum Asked {
    /// A new account of this connector ("Use another account…").
    Add(String),
    /// Choose photos in the service's page under this account.
    Pick(String),
    Reconnect(String),
    /// Settings > Accounts, where accounts are renamed and disconnected.
    Manage,
}

/// The name an account is shown by: its saved source's name, else its
/// own; with its address after it, once known ("Google Photos ·
/// me@example.com").
pub(crate) fn header_of(account: &Account, name: Option<&str>) -> String {
    let name = name.unwrap_or(&account.label);
    match account.email() {
        Some(email) if !name.contains(email) => format!("{name} · {email}"),
        _ => name.to_owned(),
    }
}

/// An account's menu in the Sources column, drawn in the menu's `ui`:
/// "Choose photos…" when its service's page chooses them (`picks`),
/// "Reconnect", "Manage accounts…", then what `items` adds (a saved
/// source's own items).
pub(crate) fn account_menu(
    ui: &mut egui::Ui,
    picks: bool,
    id: &str,
    items: &mut dyn FnMut(&mut egui::Ui),
    t: &dyn Fn(Message) -> String,
) -> Option<Asked> {
    let mut asked = None;
    let choose = t(Message::new("gui-account-choose", "Choose photos…"));
    if picks && menu_item(ui, &choose) {
        asked = Some(Asked::Pick(id.to_owned()));
    }
    if menu_item(ui, &t(Message::new("gui-account-reconnect", "Reconnect"))) {
        asked = Some(Asked::Reconnect(id.to_owned()));
    }
    if menu_item(
        ui,
        &t(Message::new("gui-account-manage", "Manage accounts…")),
    ) {
        asked = Some(Asked::Manage);
    }
    items(ui);
    asked
}

/// An item of an account's menu: the action's button, which egui's menu
/// style draws as a menu's item; the menu closes once it is clicked.
fn menu_item(ui: &mut egui::Ui, label: &str) -> bool {
    let clicked = helios_ui::action(ui, Action::Secondary, label).clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// A spinner before `text`, wrapped to the width left: a step working.
fn working(ui: &mut egui::Ui, text: String) {
    ui.horizontal_top(|ui| {
        ui.add(Spinner::new());
        // The text wraps to the column's width: a line wider than the
        // column would widen its content past its edge.
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        ui.text_role(TextRole::Body, text);
    });
}

/// The field of a connection form's value, in the form grid's value
/// column (its name in the column before): egui-pop's text input, a
/// secret typed in its masked input (bullets in the field, and its value
/// never in the accessibility tree). Named `label` for assistive
/// technologies and agents.
fn form_field(ui: &mut egui::Ui, label: &str, secret: bool, value: &mut String) {
    let width = ui.available_width();
    let input = if secret {
        Input::masked(value, label)
    } else {
        Input::text(value, label)
    };
    let _ = input.width(width).show(ui);
}

impl Accounts {
    /// Whether accounts can be listed: a library is open.
    pub(crate) fn has_book(&self) -> bool {
        self.book.is_some()
    }
}

/// The consent dialog, while a plugin's capabilities are asked for: the
/// plugin's name and id, each capability it lacks with the reason its
/// manifest gives, Allow and Don't allow. Allow grants them all off the
/// interface's thread; Don't allow says calmly that nothing ran and where
/// to allow them later; Escape closes it, nothing granted. The action held
/// is given back, to run without asking again, once the broker says the
/// plugin lacks nothing or the grants are done.
pub(crate) fn consent_dialog(
    ctx: &egui::Context,
    accounts: &mut Accounts,
    t: &dyn Fn(Message) -> String,
) -> Option<Asked> {
    if let Some(ran) = accounts.follow_consent() {
        ctx.request_repaint();
        return Some(ran);
    }
    let Some(Consent::Asking(consent)) = accounts.consent.as_mut() else {
        return None;
    };
    let (mut allow, mut close) = (false, false);
    let title = t(Message::new("gui-consent-title", "Allow { $plugin }?")
        .with("plugin", consent.title.clone()));
    // Escape or a click beside it closes it as Don't allow would, without
    // its word: nothing granted, nothing run.
    let mut spec =
        OverlaySpec::new("helios.plugin.consent", &title, OverlayKind::Modal).width(400.0);
    spec.dismiss_on_outside = true;
    let mut open = true;
    overlay::show(ctx, &spec, &mut open, None, |ui| {
        ui.text_role(TextRole::Title, title.clone());
        ui.muted(t(
            Message::new("gui-consent-from", "Plugin { $id }").with("id", consent.plugin.clone())
        ));
        ui.space_role(Space::Group);
        if consent.declined {
            ui.text_role(TextRole::Body, t(Message::new(
                "gui-consent-declined",
                "Nothing was changed: { $plugin } does not run without these permissions. You can allow them later in Settings > Plugins.",
            )
            .with("plugin", consent.title.clone())));
            let word = t(Message::new("gui-connect-close", "Close"));
            if helios_ui::action(ui, Action::Secondary, &word).clicked() {
                close = true;
            }
            return;
        }
        ui.text_role(
            TextRole::Body,
            t(Message::new(
                "gui-consent-asks",
                "{ $plugin } asks for your permission to:",
            )
            .with("plugin", consent.title.clone())),
        );
        // Each reason its own line of text, after its bullet.
        for c in &consent.capabilities {
            ui.horizontal_wrapped(|ui| {
                ui.text_role(TextRole::Body, "•");
                ui.text_role(TextRole::Body, c.reason.clone());
            });
        }
        ui.space_role(Space::Group);
        ui.muted(t(Message::new(
            "gui-consent-later",
            "Helios remembers your answer; Settings > Plugins changes it.",
        )));
        ui.horizontal(|ui| {
            let word = t(Message::new("gui-consent-allow", "Allow"));
            if helios_ui::action(ui, Action::Primary, &word).clicked() {
                allow = true;
            }
            let word = t(Message::new("gui-consent-deny", "Don't allow"));
            if helios_ui::action(ui, Action::Secondary, &word).clicked() {
                consent.declined = true;
                ui.ctx().request_repaint();
            }
        });
    });
    if !allow && !open {
        close = true;
    }
    // What the answer changed is drawn at once: the window repaints only
    // when asked.
    if close || allow {
        ctx.request_repaint();
    }
    if close {
        accounts.consent = None;
    }
    if allow {
        accounts.allow();
    }
    None
}

/// The connection's dialog, while one runs or until its end is seen:
/// the step's form, a spinner, the browser's page, why it failed, or
/// that the account is connected. Closed by Cancel or Close.
pub(crate) fn connect_dialog(
    ctx: &egui::Context,
    accounts: &mut Accounts,
    t: &dyn Fn(Message) -> String,
) {
    let Some(connecting) = accounts.connecting.as_mut() else {
        return;
    };
    let status = connecting.session.status();
    // The browser's page was opened by the session itself (never a web
    // view: services refuse them); the dialog offers it again.
    let opener = accounts.opener.clone();
    let mut close = false;
    let title = t(Message::new("gui-connect-title", "Connect { $source }")
        .with("source", connecting.label.clone()));
    // Only its own Cancel or Close ends it: Escape and a click beside it
    // do nothing while a step runs.
    let spec = OverlaySpec::new("helios.import.connect", &title, OverlayKind::Modal)
        .width(360.0)
        .keep_on_escape();
    let mut open = true;
    let cancel = t(Message::new("gui-connect-cancel", "Cancel"));
    let close_word = t(Message::new("gui-connect-close", "Close"));
    overlay::show(ctx, &spec, &mut open, None, |ui| {
        ui.text_role(TextRole::Title, title.clone());
        ui.space_role(Space::Inline);
        match &status {
            Status::Working { .. } => {
                working(ui, t(Message::new("gui-connect-working", "Connecting…")));
                if helios_ui::action(ui, Action::Secondary, &cancel).clicked() {
                    connecting.session.cancel();
                }
            }
            Status::Form {
                step,
                fields,
                error,
            } => {
                if connecting.form.as_deref() != Some(step.as_str()) {
                    connecting.form = Some(step.clone());
                    connecting.values = fields
                        .iter()
                        .map(|f| (f.id.clone(), f.default.clone()))
                        .collect();
                }
                let form = Grid::new(
                    "helios.import.connect.form",
                    [Track::CONTENT, Track::fr(1.0)],
                );
                let values = &mut connecting.values;
                ui.grid(form, |g| {
                    for field in fields {
                        let label = t(Message::new(&field.label.key, &field.label.en));
                        g.cell(|ui| ui.text_role(TextRole::Body, label.clone()));
                        let value = values.entry(field.id.clone()).or_default();
                        g.cell(|ui| form_field(ui, &label, field.kind == FieldKind::Secret, value));
                        if let Some(help) = &field.help {
                            g.cell(|_| ());
                            g.cell(|ui| ui.muted(t(Message::new(&help.key, &help.en))));
                        }
                    }
                });
                if let Some(e) = error {
                    ui.text_tone(Tone::Warning, e);
                }
                ui.horizontal(|ui| {
                    let next = t(Message::new("gui-connect-next", "Connect"));
                    if helios_ui::action(ui, Action::Primary, &next).clicked() {
                        connecting.session.answer(connecting.values.clone());
                    }
                    if helios_ui::action(ui, Action::Secondary, &cancel).clicked() {
                        connecting.session.cancel();
                    }
                });
            }
            Status::Browser { url, .. } => {
                working(
                    ui,
                    t(Message::new(
                        "gui-connect-browser",
                        "Sign in in your browser, then come back here.",
                    )),
                );
                browser_link(ui, url, &opener, t);
                if helios_ui::action(ui, Action::Secondary, &cancel).clicked() {
                    connecting.session.cancel();
                }
            }
            Status::Connected(account) => {
                ui.text_role(
                    TextRole::Body,
                    t(
                        Message::new("gui-connect-done", "{ $account } is connected.")
                            .with("account", account.label.clone()),
                    ),
                );
                if helios_ui::action(ui, Action::Secondary, &close_word).clicked() {
                    close = true;
                }
            }
            Status::Failed { why, .. } => {
                ui.text_tone(
                    Tone::Warning,
                    t(
                        Message::new("gui-connect-failed", "Not connected: { $why }")
                            .with("why", why.clone()),
                    ),
                );
                if helios_ui::action(ui, Action::Secondary, &close_word).clicked() {
                    close = true;
                }
            }
            Status::Cancelled => close = true,
        }
    });
    if close {
        accounts.close();
    }
}

/// The header line of an account in the Detail column: the account
/// once, then at the end of the line its menu ("Reconnect", "Use another
/// account…", "Manage accounts…") and, with `more`, "Choose more…".
fn header_ui(
    ui: &mut egui::Ui,
    account: &Account,
    header: &str,
    more: bool,
    t: &dyn Fn(Message) -> String,
) -> Option<Asked> {
    let mut asked = None;
    let id = account.id.as_str();
    ui.horizontal(|ui| {
        ui.text_role(TextRole::Body, header);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // The menu's button: a drawn icon (the fonts have no "⋯"),
            // named for screen readers and tests.
            let name = t(Message::new("gui-account-menu", "Account"));
            let button = ui.add(Icon::More.label(&name).sense_click());
            egui::Popup::menu(&button).show(|ui| {
                if menu_item(ui, &t(Message::new("gui-account-reconnect", "Reconnect"))) {
                    asked = Some(Asked::Reconnect(id.to_owned()));
                }
                let another = t(Message::new("gui-account-another", "Use another account…"));
                if menu_item(ui, &another) {
                    asked = Some(Asked::Add(account.connector.clone()));
                }
                if menu_item(
                    ui,
                    &t(Message::new("gui-account-manage", "Manage accounts…")),
                ) {
                    asked = Some(Asked::Manage);
                }
            });
            if more
                && helios_ui::action(
                    ui,
                    Action::Secondary,
                    &t(Message::new("gui-choose-more-short", "Choose more…")),
                )
                .tip(t(Message::new(
                    "gui-choose-more-hint",
                    "Opens the page again: the photos chosen there are added to these",
                )))
                .clicked()
            {
                asked = Some(Asked::Pick(id.to_owned()));
            }
        });
    });
    asked
}

/// The Detail column's part for an account whose photos are chosen in
/// the service's own page (`service`, "Google Photos"): one header line,
/// the account with its menu ("Reconnect", "Use another account…",
/// "Manage accounts…") and, once photos are chosen (`chosen`), "Choose
/// more…"; then where it stands, each state with its one primary action:
///
/// - connected, nothing chosen: "Choose photos in Google Photos…";
/// - the service's page open in the browser: a status line, the account
///   the browser must be signed in to, the page to open again or copy,
///   and Cancel; the rest of the window stays usable;
/// - photos chosen: they fill the Contents column's grid
///   ([`super::import_chosen`]), said here;
/// - nothing chosen, the page closed: said, and choose again;
/// - access refused, or an account signed in before Helios asked who it
///   is: "Reconnect";
/// - the service unreachable: why, "Try again".
///
/// Where the photos go is never asked: the source's `download` folder
/// ([`download_folder`]), shown in its Parameters.
#[allow(
    clippy::too_many_arguments,
    reason = "the accounts, connectors and the source's id, header, service and chosen state, plus the translator"
)]
pub(crate) fn choose_ui(
    ui: &mut egui::Ui,
    accounts: &mut Accounts,
    connectors: &Connectors,
    id: &str,
    header: &str,
    service: &str,
    chosen: bool,
    t: &dyn Fn(Message) -> String,
) -> Option<Asked> {
    let account = accounts.listed().iter().find(|a| a.id == id).cloned();
    let Some(account) = account else {
        ui.muted(header);
        return None;
    };
    let mut asked = header_ui(ui, &account, header, chosen, t);
    ui.space_role(Space::Group);
    let who = account.email().unwrap_or(&account.label).to_owned();
    let primary = |ui: &mut egui::Ui, text: String| -> bool {
        ui.vertical_centered(|ui| helios_ui::action(ui, Action::Primary, &text).clicked())
            .inner
    };
    let choose = t(
        Message::new("gui-choose-photos", "Choose photos in { $service }…")
            .with("service", service.to_owned()),
    );
    let reconnect_who = t(
        Message::new("gui-choose-reconnect", "Reconnect { $account }").with("account", who.clone()),
    );
    let refused = |ui: &mut egui::Ui| {
        ui.text_tone(
            Tone::Warning,
            t(Message::new(
                "gui-choose-refused",
                "▲ { $service } no longer lets Helios read this account.",
            )
            .with("service", service.to_owned())),
        );
        ui.muted(t(Message::new(
            "gui-choose-refused-why",
            "This happens when access was removed in the account's settings at { $service }, or when the access Helios was given ran out.",
        )
        .with("service", service.to_owned())));
        ui.space_role(Space::Group);
    };
    let reconnect = Some(Asked::Reconnect(id.to_owned()));
    let pick = Some(Asked::Pick(id.to_owned()));
    // Where the account stands comes first: nothing is chosen from an
    // account Helios cannot read.
    match &account.state {
        AccountState::NeedsAttention { .. } => {
            refused(ui);
            if primary(ui, reconnect_who) {
                asked = reconnect;
            }
            return asked;
        }
        AccountState::NotConnected => {
            ui.text_role(
                TextRole::Body,
                t(Message::new(
                    "gui-choose-not-connected",
                    "This account is not connected.",
                )),
            );
            ui.space_role(Space::Group);
            let connect = t(Message::new("gui-choose-connect", "Connect { $service }")
                .with("service", service.to_owned()));
            if primary(ui, connect) {
                asked = reconnect;
            }
            return asked;
        }
        AccountState::Connecting { .. } => {
            working(
                ui,
                t(Message::new(
                    "gui-choose-connecting",
                    "Sign in in your browser, then come back here.",
                )),
            );
            return asked;
        }
        AccountState::Connected => {}
    }
    if accounts.identity_missing(&account) {
        ui.text_role(
            TextRole::Body,
            t(Message::new(
                "gui-choose-identity",
                "Reconnect once to show which account this is.",
            )),
        );
        ui.space_role(Space::Group);
        if primary(ui, t(Message::new("gui-account-reconnect", "Reconnect"))) {
            asked = reconnect;
        }
        return asked;
    }
    if !accounts.picks(id, connectors) {
        ui.muted(t(Message::new(
            "gui-import-browse-not-listed",
            "Helios does not list this source's photos here yet.",
        )));
        return asked;
    }
    let opener = accounts.opener.clone();
    let status = accounts
        .picking
        .as_ref()
        .filter(|p| p.account == id)
        .map(Picking::status);
    let warned = |ui: &mut egui::Ui, text: String| {
        ui.text_tone(Tone::Warning, text);
        ui.space_role(Space::Group);
    };
    let cancel_word = t(Message::new("gui-connect-cancel", "Cancel"));
    let mut cancel = false;
    match status {
        // A refusal is the account's own state, said above while it lasts:
        // a picking refused before the account was connected again is
        // over, and the photos are chosen afresh.
        None | Some(PickStatus::Cancelled | PickStatus::SignIn) => {
            if primary(ui, choose) {
                asked = pick;
            }
            ui.space_role(Space::Inline);
            ui.vertical_centered(|ui| {
                ui.muted(t(Message::new(
                    "gui-choose-about",
                    "{ $service } opens in your browser. Choose your photos, press Done there, then come back here.",
                )
                .with("service", service.to_owned())));
            });
        }
        Some(PickStatus::Starting) => {
            working(
                ui,
                t(Message::new("gui-choose-opening", "Opening { $service }…")
                    .with("service", service.to_owned())),
            );
            cancel = helios_ui::action(ui, Action::Secondary, &cancel_word).clicked();
        }
        Some(PickStatus::Browser { url }) => {
            working(
                ui,
                t(Message::new(
                    "gui-choose-waiting",
                    "Choose your photos in the browser, press Done there, then come back here.",
                )),
            );
            ui.muted(t(Message::new(
                "gui-choose-signed-in",
                "{ $service } shows the photos of the account your browser is signed in to: { $account }.",
            )
            .with("service", service.to_owned())
            .with("account", who)));
            ui.horizontal_wrapped(|ui| {
                ui.muted(t(Message::new(
                    "gui-choose-not-open",
                    "The page did not open?",
                )));
                let again = t(Message::new("gui-choose-open-again", "Open it again"));
                if helios_ui::row_action(ui, Action::Secondary, &again).clicked() {
                    opener(&url);
                }
                let copy = t(Message::new("gui-choose-copy-link", "Copy the link"));
                if helios_ui::row_action(ui, Action::Secondary, &copy)
                    .tip(url.clone())
                    .clicked()
                {
                    ui.ctx().copy_text(url.clone());
                }
            });
            cancel = helios_ui::action(ui, Action::Secondary, &cancel_word).clicked();
        }
        // The photos chosen fill the grid, "Choose more…" in the header;
        // none left there: chosen again.
        Some(PickStatus::Chosen) if chosen => {
            ui.text_role(
                TextRole::Body,
                t(Message::new(
                    "gui-choose-chosen",
                    "The photos chosen show in the middle: tick the ones to import, then press Import.",
                )),
            );
        }
        Some(PickStatus::Chosen) => {
            if primary(ui, choose) {
                asked = pick;
            }
        }
        Some(PickStatus::Nothing) => {
            ui.text_role(
                TextRole::Body,
                t(Message::new("gui-choose-nothing", "No photos were chosen.")),
            );
            ui.space_role(Space::Group);
            if primary(ui, choose) {
                asked = pick;
            }
        }
        Some(PickStatus::Expired) => {
            warned(
                ui,
                t(Message::new(
                    "gui-choose-closed",
                    "The { $service } page has closed. Open it again to choose your photos.",
                )
                .with("service", service.to_owned())),
            );
            if primary(ui, choose) {
                asked = pick;
            }
        }
        Some(PickStatus::Unreachable(why)) => {
            warned(
                ui,
                t(Message::new(
                    "gui-choose-unreachable",
                    "Could not reach { $service }: { $why }",
                )
                .with("service", service.to_owned())
                .with("why", why)),
            );
            if primary(ui, t(Message::new("gui-choose-try-again", "Try again"))) {
                asked = pick;
            }
        }
    }
    if let Some(p) = accounts.picking.as_ref().filter(|p| p.account == id) {
        if cancel {
            p.cancel.cancel();
        }
        // Cancelled: back to the account's primary action.
        if p.status() == PickStatus::Cancelled {
            accounts.picking = None;
            ui.ctx().request_repaint();
        }
    }
    asked
}
