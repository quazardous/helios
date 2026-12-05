//! Is a newer Helios out? The desktop's update check: one unauthenticated
//! GET of GitHub's `releases/latest`, off the interface thread, its answer
//! read by `helios_update` (the package this copy runs from, the verdict,
//! how to update it). Nothing is ever downloaded, installed or run.
//!
//! - **What is sent:** the request alone, with `User-Agent: Helios` and
//!   the `ETag` of the last answer (`If-None-Match`); no version, system or
//!   identifier. The versions are compared here.
//! - **When:** the `updates.check` setting (`off` by default, `weekly`,
//!   `daily`) runs it a while after start, then as often as it says;
//!   after a failure it waits 1 hour, then 6, then 24 ([`backoff`]).
//!   Help › Check for updates… runs it at once, the setting off or not.
//! - **Where it is kept:** the last answer, its `ETag` and when it was read
//!   ([`Cache`]), in a file of the user's cache folder: a 304 reuses it.
//!
//! The shell's part (`crate::shell` `updates`) starts the worker, passes
//! its result through the bus and shows it: the status bar's symbol, the
//! Decisions panel's entry and the Updates page.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use helios_core::Message;
use helios_shell::handback::Handback;
use helios_update::{Instruction, Package, Release, Verdict};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};

/// The setting: `off`, `weekly` or `daily` (`helios_shell::settings`).
pub const SETTING: &str = "updates.check";

/// The environment variable a debug build reads the API's base from, in
/// place of GitHub's (a local stub server).
pub const URL_ENV: &str = "HELIOS_UPDATE_URL";

/// GitHub's REST API.
pub const GITHUB_API: &str = "https://api.github.com";

/// The cache file, in the user's cache folder.
pub const CACHE_FILE: &str = "update-check.json";

/// How long the request may take, all in.
pub const TIMEOUT: Duration = Duration::from_secs(10);

/// How often the setting asks for a check.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Frequency {
    #[default]
    Off,
    Weekly,
    Daily,
}

impl Frequency {
    /// The setting's value; anything else is off.
    pub fn of(value: &str) -> Frequency {
        match value {
            "daily" => Frequency::Daily,
            "weekly" => Frequency::Weekly,
            _ => Frequency::Off,
        }
    }

    /// The time between two automatic checks; none when off.
    pub fn period(self) -> Option<Duration> {
        match self {
            Frequency::Off => None,
            Frequency::Weekly => Some(Duration::from_hours(24 * 7)),
            Frequency::Daily => Some(Duration::from_hours(24)),
        }
    }
}

/// The wait after `failures` failed checks in a row: 1 hour, then 6,
/// then 24.
pub fn backoff(failures: u32) -> Duration {
    match failures {
        0 => Duration::ZERO,
        1 => Duration::from_hours(1),
        2 => Duration::from_hours(6),
        _ => Duration::from_hours(24),
    }
}

/// Seconds since 1970.
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Where and what the check asks, and about which copy of Helios.
#[derive(Clone, Debug)]
pub struct Config {
    /// The API's base: GitHub's, or a stub's in tests.
    pub base_url: String,
    /// The running version.
    pub running: semver::Version,
    /// The package this copy runs from.
    pub package: Package,
    /// Rust's architecture name (`x86_64`, `aarch64`).
    pub arch: String,
    /// The cache file; none keeps the answer in memory only.
    pub cache: Option<PathBuf>,
    /// The first automatic check waits this long after start.
    pub first_after: Duration,
}

impl Config {
    /// This desktop: GitHub (or [`URL_ENV`] in a debug build), the
    /// running version, the package detected, the cache in `cache_dir`.
    pub fn desktop(cache_dir: Option<&Path>) -> Config {
        let version = env!("HELIOS_VERSION");
        let base_url = std::env::var(URL_ENV)
            .ok()
            .filter(|u| cfg!(debug_assertions) && !u.trim().is_empty())
            .unwrap_or_else(|| GITHUB_API.to_owned());
        Config {
            base_url,
            running: helios_update::parse_version(version)
                .unwrap_or_else(|| semver::Version::new(0, 0, 0)),
            package: helios_update::detect(&helios_update::Snapshot::capture(
                version,
                helios_update::Program::Desktop,
            )),
            arch: std::env::consts::ARCH.to_owned(),
            cache: cache_dir.map(|d| d.join(CACHE_FILE)),
            first_after: Duration::from_mins(1),
        }
    }

    /// The URL of the latest release.
    pub fn latest_url(&self) -> String {
        format!(
            "{}/repos/{}/releases/latest",
            self.base_url.trim_end_matches('/'),
            helios_update::REPOSITORY
        )
    }
}

/// What the check knows, kept between runs ([`CACHE_FILE`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cache {
    /// The last answer read, as GitHub gave it.
    pub latest: Option<String>,
    /// Its `ETag`.
    pub etag: Option<String>,
    /// When it was last read (or confirmed by a 304), in seconds since
    /// 1970.
    pub checked_at: Option<u64>,
    /// Failed checks in a row, and when the last one failed.
    pub failures: u32,
    pub failed_at: Option<u64>,
}

impl Cache {
    /// The file's cache; empty when there is none or it does not read.
    pub fn load(path: &Path) -> Cache {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    /// Writes it, through a file beside it.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let part = path.with_extension("json.part");
        std::fs::write(&part, text).map_err(|e| e.to_string())?;
        std::fs::rename(&part, path).map_err(|e| e.to_string())
    }

    /// When the next automatic check is due, in seconds since 1970, at
    /// `frequency`: a period after the last answer, and after a failure
    /// not before its [`backoff`]. None when the setting is off.
    pub fn next_due(&self, frequency: Frequency) -> Option<u64> {
        let period = frequency.period()?.as_secs();
        let after_answer = self.checked_at.map_or(0, |at| at + period);
        let after_failure = self
            .failed_at
            .map_or(0, |at| at + backoff(self.failures).as_secs());
        Some(after_answer.max(after_failure))
    }

    /// The release last read, when it reads.
    pub fn release(&self) -> Option<Release> {
        Release::parse(self.latest.as_deref()?).ok()
    }
}

/// What the check knows now, shared with the worker.
#[derive(Clone, Debug, Default)]
pub struct State {
    pub cache: Cache,
    /// A check is under way.
    pub checking: bool,
    /// Checks ended since start (each one changes what is shown).
    pub runs: u64,
    /// Why the last check failed (offline, no answer, an answer that does
    /// not read); none after a check that read an answer.
    pub error: Option<String>,
}

/// What a GET of the latest release gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fetched {
    /// A new answer, with its `ETag`.
    Fresh { body: String, etag: Option<String> },
    /// The answer kept is still the latest (304).
    NotModified,
}

/// One GET of `url`, with `etag` as `If-None-Match`: `User-Agent: Helios`
/// and nothing else of this machine.
pub fn fetch(url: &str, etag: Option<&str>) -> Result<Fetched, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .user_agent("Helios")
        .http_status_as_error(false)
        .build()
        .into();
    let mut request = agent
        .get(url)
        .header("Accept", "application/vnd.github+json");
    if let Some(etag) = etag {
        request = request.header("If-None-Match", etag);
    }
    let mut response = request.call().map_err(|e| e.to_string())?;
    match response.status().as_u16() {
        304 => Ok(Fetched::NotModified),
        200 => {
            let etag = response
                .headers()
                .get("etag")
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let body = response
                .body_mut()
                .read_to_string()
                .map_err(|e| e.to_string())?;
            Ok(Fetched::Fresh { body, etag })
        }
        status => Err(format!("HTTP {status}")),
    }
}

/// Runs one check on its own thread (`helios-update-check`), its result delivered
/// to `state` (which wakes the interface). The caller marked it
/// `checking`. False when no thread could be started (said in `state`).
pub fn spawn(config: &Config, state: &Handback<State>) -> bool {
    let (url, cache_file, state_in) = (config.latest_url(), config.cache.clone(), state.clone());
    let spawned = std::thread::Builder::new()
        .name("helios-update-check".into())
        .spawn(move || {
            let etag = state_in.read(|s| {
                // A 304 needs the answer it confirms.
                s.cache.latest.as_ref().and(s.cache.etag.clone())
            });
            let fetched = fetch(&url, etag.as_deref());
            let cache = state_in.deliver(|s| {
                settle(s, fetched, now_secs());
                s.cache.clone()
            });
            if let Some(path) = cache_file
                && let Err(e) = cache.save(&path)
            {
                log::warn!(target: "helios::update", "{}: {e}", path.display());
            }
        });
    match spawned {
        Ok(_) => true,
        Err(e) => {
            state.deliver(|s| settle(s, Err(format!("no thread: {e}")), now_secs()));
            false
        }
    }
}

/// `fetched` at `now` written into `s`: the answer kept (a fresh one
/// that reads, or the one a 304 confirms), or the failure counted.
pub fn settle(s: &mut State, fetched: Result<Fetched, String>, now: u64) {
    let read = match fetched {
        Ok(Fetched::Fresh { body, etag }) => match Release::parse(&body) {
            Ok(_) => {
                s.cache.latest = Some(body);
                s.cache.etag = etag;
                Ok(())
            }
            Err(e) => Err(format!("the answer does not read: {e}")),
        },
        Ok(Fetched::NotModified) => Ok(()),
        Err(e) => Err(e),
    };
    match read {
        Ok(()) => {
            s.cache.checked_at = Some(now);
            s.cache.failures = 0;
            s.cache.failed_at = None;
            s.error = None;
            log::info!(target: "helios::update", "checked");
        }
        Err(e) => {
            s.cache.failures = s.cache.failures.saturating_add(1);
            s.cache.failed_at = Some(now);
            log::info!(target: "helios::update", "could not check: {e}");
            s.error = Some(e);
        }
    }
    s.checking = false;
    s.runs += 1;
}

/// The verdict on the release kept, for `config`'s copy.
pub fn verdict(config: &Config, cache: &Cache) -> Option<Verdict> {
    let release = cache.release()?;
    helios_update::check(
        &config.package,
        &config.arch,
        &config.running,
        &release,
        None,
    )
}

/// The version to update to, when one is available for this package.
pub fn available(config: &Config, cache: &Cache) -> Option<semver::Version> {
    match verdict(config, cache)? {
        Verdict::Available { version, .. } => Some(version),
        _ => None,
    }
}

/// "5 minutes ago", for a time `secs` ago.
fn ago(secs: u64) -> Message {
    match secs {
        0..60 => Message::new("gui-update-ago-now", "just now"),
        60..3600 => Message::new("gui-update-ago-minutes", "{ $count } minutes ago")
            .with("count", secs / 60),
        3600..86_400 => {
            Message::new("gui-update-ago-hours", "{ $count } hours ago").with("count", secs / 3600)
        }
        _ => {
            Message::new("gui-update-ago-days", "{ $count } days ago").with("count", secs / 86_400)
        }
    }
}

/// `update.state`'s answer, the Updates page's reads: this version
/// (`/running`), the latest (`/latest`), how it stands (`/state`, with its
/// tone), when it was last checked (`/checked`), how to update this
/// package (`/how`, and its lines to copy in `/lines`), and the latest
/// release's notes (`/whatsNew`); `available` the version to update to.
pub fn answer(t: &dyn Fn(Message) -> String, config: &Config, state: &State, now: u64) -> Json {
    let release = state.cache.release();
    let verdict = verdict(config, &state.cache);
    let text_tone = |m: Message, tone: &str| json!({ "text": t(m), "tone": tone });
    let status = if state.checking && state.runs == 0 && release.is_none() {
        text_tone(Message::new("gui-update-checking", "Checking…"), "info")
    } else if let Some(e) = &state.error {
        text_tone(
            Message::new("gui-update-could-not-check", "Could not check: { $why }")
                .with("why", e.as_str()),
            "warning",
        )
    } else {
        match &verdict {
            None if release.is_some() => text_tone(
                Message::new(
                    "gui-update-unreadable",
                    "Could not check: the latest release has no version",
                ),
                "warning",
            ),
            None => text_tone(
                Message::new("gui-update-not-yet", "Not checked yet"),
                "info",
            ),
            Some(Verdict::UpToDate) => {
                text_tone(Message::new("gui-update-up-to-date", "Up to date"), "success")
            }
            Some(Verdict::Ahead) => text_tone(
                Message::new(
                    "gui-update-ahead",
                    "This version is newer than the latest release",
                ),
                "info",
            ),
            Some(Verdict::Pending { version, .. }) => text_tone(
                Message::new(
                    "gui-update-pending",
                    "Helios { $version } is out; its files for this package are still being published",
                )
                .with("version", version.to_string()),
                "info",
            ),
            Some(Verdict::Available { version, .. }) => text_tone(
                Message::new("gui-update-available", "Helios { $version } is out")
                    .with("version", version.to_string()),
                "accent",
            ),
        }
    };
    let checked = match state.cache.checked_at {
        Some(at) => t(ago(now.saturating_sub(at))),
        None => t(Message::new("gui-update-never", "never")),
    };
    let (how, lines) = match &verdict {
        Some(Verdict::Available { instruction, .. }) => how_to(t, instruction),
        _ => (
            t(Message::new("gui-update-nothing-to-do", "Nothing to do")),
            Vec::new(),
        ),
    };
    let notes = release
        .as_ref()
        .map(Release::notes)
        .map(|n| n.trim().to_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "—".to_owned());
    let lines: Vec<Json> = lines
        .into_iter()
        .enumerate()
        .map(|(i, (line, note))| json!({ "id": i.to_string(), "line": line, "note": note }))
        .collect();
    json!({
        "running": config.running.to_string(),
        "latest": release
            .as_ref()
            .and_then(Release::version)
            .map_or_else(|| "—".to_owned(), |v| v.to_string()),
        "state": status,
        "checked": checked,
        "how": how,
        "lines": lines,
        "whatsNew": notes,
        "available": available(config, &state.cache).map(|v| v.to_string()),
        "checking": state.checking,
    })
}

/// How to update, in words, and the lines to copy, each with a note.
fn how_to(t: &dyn Fn(Message) -> String, i: &Instruction) -> (String, Vec<(String, String)>) {
    let sha = |s: &Option<String>| {
        s.as_ref().map(|s| {
            (
                s.clone(),
                t(Message::new("gui-update-sha256", "its SHA-256")),
            )
        })
    };
    match i {
        Instruction::Commands {
            lines,
            sums_url,
            then,
        } => {
            let mut out: Vec<(String, String)> =
                lines.iter().map(|l| (l.clone(), String::new())).collect();
            if let Some(url) = sums_url {
                out.push((
                    url.clone(),
                    t(Message::new(
                        "gui-update-sums",
                        "the release's checksums, to check the files",
                    )),
                ));
            }
            if then.is_some() {
                out.push((
                    t(Message::new(
                        "gui-update-recreate",
                        "Then recreate the container from the new image.",
                    )),
                    String::new(),
                ));
            }
            (
                t(Message::new(
                    "gui-update-how-commands",
                    "Run these lines in a terminal, in order. Helios never runs them itself.",
                )),
                out,
            )
        }
        Instruction::Link { page, url, sha256 } => {
            let mut out = vec![(
                url.clone(),
                t(Message::new("gui-update-file", "the file to download")),
            )];
            out.extend(sha(sha256));
            out.push((
                page.clone(),
                t(Message::new("gui-update-page", "the release's page")),
            ));
            (
                t(Message::new(
                    "gui-update-how-link",
                    "Download this file, check its SHA-256, and use it in place of this copy.",
                )),
                out,
            )
        }
        Instruction::InAppDownload { file, url, sha256 } => {
            let mut out = vec![(
                url.clone(),
                t(Message::new("gui-update-file", "the file to download")),
            )];
            out.extend(sha(sha256));
            (
                t(Message::new(
                    "gui-update-how-appimage",
                    "Download { $file }, check its SHA-256, and put it in place of this AppImage.",
                )
                .with("file", file.as_str())),
                out,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LATEST: &str = include_str!("../../helios-update/fixtures/latest.json");

    fn english(m: Message) -> String {
        helios_i18n::message(&helios_i18n::I18n::new("en"), &m)
    }

    fn config(running: &str) -> Config {
        Config {
            base_url: "http://127.0.0.1:1".into(),
            running: semver::Version::parse(running).unwrap(),
            package: Package::System {
                format: helios_update::Format::Rpm,
                package: helios_update::SystemPackage::Desktop,
            },
            arch: "x86_64".into(),
            cache: None,
            first_after: Duration::ZERO,
        }
    }

    #[test]
    fn the_setting_reads_off_weekly_daily_and_off_for_anything_else() {
        assert_eq!(Frequency::of("daily"), Frequency::Daily);
        assert_eq!(Frequency::of("weekly"), Frequency::Weekly);
        assert_eq!(Frequency::of("off"), Frequency::Off);
        assert_eq!(Frequency::of("hourly"), Frequency::Off);
        assert_eq!(Frequency::Off.period(), None);
    }

    #[test]
    fn the_next_check_waits_a_period_then_backs_off_after_failures() {
        let day = 86_400;
        let mut c = Cache::default();
        assert_eq!(c.next_due(Frequency::Off), None, "off: never");
        assert_eq!(c.next_due(Frequency::Daily), Some(0), "never checked: now");
        c.checked_at = Some(1_000);
        assert_eq!(c.next_due(Frequency::Daily), Some(1_000 + day));
        assert_eq!(c.next_due(Frequency::Weekly), Some(1_000 + 7 * day));
        // Failures: 1 h, 6 h, then a day after the last.
        let mut c = Cache::default();
        let mut s = State {
            cache: c.clone(),
            ..State::default()
        };
        for (n, wait) in [(1, 3_600), (2, 6 * 3_600), (3, day), (4, day)] {
            settle(&mut s, Err("offline".into()), 5_000);
            c = s.cache.clone();
            assert_eq!(c.failures, n);
            assert_eq!(c.next_due(Frequency::Daily), Some(5_000 + wait), "{n}");
        }
        // An answer clears them.
        settle(
            &mut s,
            Ok(Fetched::Fresh {
                body: LATEST.into(),
                etag: Some("\"e1\"".into()),
            }),
            9_000,
        );
        assert_eq!(s.cache.failures, 0);
        assert_eq!(s.cache.next_due(Frequency::Daily), Some(9_000 + day));
        assert_eq!(s.runs, 5);
    }

    #[test]
    fn a_304_keeps_the_answer_and_an_unreadable_one_is_a_failure() {
        let mut s = State::default();
        settle(
            &mut s,
            Ok(Fetched::Fresh {
                body: LATEST.into(),
                etag: Some("\"e1\"".into()),
            }),
            10,
        );
        settle(&mut s, Ok(Fetched::NotModified), 20);
        assert_eq!(s.cache.checked_at, Some(20));
        assert_eq!(s.cache.etag.as_deref(), Some("\"e1\""));
        assert!(s.cache.release().is_some());
        settle(
            &mut s,
            Ok(Fetched::Fresh {
                body: "<html>".into(),
                etag: None,
            }),
            30,
        );
        assert!(s.error.is_some());
        assert_eq!(s.cache.etag.as_deref(), Some("\"e1\""), "the old one kept");
    }

    #[test]
    fn the_cache_reads_back_what_it_wrote() {
        let dir = std::env::temp_dir().join(format!("helios-update-cache-{}", std::process::id()));
        let path = dir.join(CACHE_FILE);
        let c = Cache {
            latest: Some(LATEST.into()),
            etag: Some("\"e\"".into()),
            checked_at: Some(7),
            failures: 1,
            failed_at: Some(8),
        };
        c.save(&path).unwrap();
        assert_eq!(Cache::load(&path), c);
        assert_eq!(Cache::load(&dir.join("missing.json")), Cache::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_page_says_the_versions_the_state_and_the_lines_to_copy() {
        let mut s = State::default();
        let c = config("0.99.0");
        let a = answer(&english, &c, &s, 100);
        assert_eq!(a["state"]["text"], "Not checked yet");
        assert_eq!(a["checked"], "never");
        assert_eq!(a["latest"], "—");
        settle(
            &mut s,
            Ok(Fetched::Fresh {
                body: LATEST.into(),
                etag: None,
            }),
            100,
        );
        let a = answer(&english, &c, &s, 100 + 7_200);
        assert_eq!(a["running"], "0.99.0");
        assert_eq!(a["latest"], "0.99.2");
        assert_eq!(a["available"], "0.99.2");
        assert_eq!(a["state"]["text"], "Helios 0.99.2 is out");
        assert_eq!(a["checked"], "2 hours ago");
        let lines = a["lines"].as_array().unwrap();
        assert!(
            lines[0]["line"]
                .as_str()
                .unwrap()
                .starts_with("sudo dnf install https://"),
            "{lines:?}"
        );
        assert!(a["whatsNew"].as_str().unwrap().contains("backups resume"));
        // Up to date: nothing to do.
        let a = answer(&english, &config("0.99.2"), &s, 200);
        assert_eq!(a["state"]["text"], "Up to date");
        assert!(a["available"].is_null());
        assert!(a["lines"].as_array().unwrap().is_empty());
        // Offline: could not check, the last answer still known.
        settle(&mut s, Err("connection refused".into()), 300);
        let a = answer(&english, &c, &s, 300);
        assert_eq!(a["state"]["text"], "Could not check: connection refused");
        assert_eq!(a["latest"], "0.99.2");
    }
}
