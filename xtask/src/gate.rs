//! `cargo xtask gate <PR>…`: the tester's tool (docs/next.md, "The
//! tester"). It takes a batch of pull requests into `next`, merges them on
//! a temporary branch made from `next`, runs the union of their test
//! manifests on the bench box, and fast-forwards `next` to that branch
//! when every job passes.
//!
//! 1. Each pull request must target `next` and carry a valid manifest
//!    (`manifest.rs`), read against its own branch's Benchfile (a pull
//!    request may add the job it asks for); one that does not is left out
//!    with its reason. The `check` and `build-gui` a manifest lists are
//!    dropped: the gate runs both anyway. A registry guard its diff from
//!    `next` calls for and its manifest misses (`guards.rs`) is added to
//!    its jobs, and the report says so.
//!    One whose `pr-lint` checks on GitHub are not all green (a job
//!    failed, or still runs) is left out, its red or pending jobs named
//!    (`catalogue`, `linters`). Each taken pull request's own `check`
//!    (clippy) then runs first on its branch, side by side; one that fails
//!    is left out with its lints.
//! 2. A temporary branch `gate/<n>` is made from `origin/next` and each
//!    pull request's branch merged into it (`--no-ff`, "Merge pull request
//!    #N from …"). A branch that does not merge cleanly is left out.
//! 3. The temporary branch is pushed and the union of the manifests runs on
//!    it, side by side (one build on the box), with ids `gate-<batch>-<n>`.
//!    The union is deduplicated and merged ([`merge`]): each other job once,
//!    and the `test-crate` lines one run per crate's targets with all their
//!    filters, so a guard every manifest lists runs once. The report says,
//!    for each run, which pull request asked for each filter; a red run
//!    points at the pull requests whose filters select the failing tests
//!    the log names, or at every pull request of the run, said suspect,
//!    when it names none ([`culprits`]).
//! 4. All green: `next` fast-forwards to the tested commit (refused if
//!    `next` moved meanwhile: run the gate again), GitHub marks the pull
//!    requests merged, and their branches and the temporary one are
//!    deleted. A red job prints its pull request, job and box id; `next`
//!    does not move, the temporary branch is deleted, and the tester fixes
//!    the pull request's own branch (mechanical) or sends it back, then
//!    gates again.
//! 5. Beside the jobs, the box builds the tested commit for the desktop
//!    (`build-gui`); a failed build is red. After a green round its programs
//!    are here, and `cargo xtask install-dev --home --from <dir>` installs them.
//!
//! Several pull requests make a merge train (`train.rs`): the same steps,
//! but a red round is bisected until the failing pull requests are
//! isolated, and each green part merges as soon as it is proven.
//!
//! The parts that need no network (the plan) are pure and tested; the
//! rest drives git, gh and `cargo xtask bench-remote`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use crate::manifest::{self, Manifest};
use crate::train::{Baseline, FailedTest, Fate, Mode, Recheck, RedRun, Rig, Round};

pub const USAGE: &str = "gate <PR> | gate <PR> <PR>… | gate --train <PR>,<PR>… [--reruns N] [--rerun]  (one pull request: merge it into next on a temporary branch, run its manifest on the box, fast-forward next when green; several: a merge train, the union of their manifests in one run, bisected on red (a red whose failing tests are in one pull request's files blames it at once; --rerun bisects anyway), each green part merged as soon as proven; see train.rs)";

/// A pull request the gate takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pr {
    pub number: u64,
    pub branch: String,
    pub base: String,
    pub title: String,
    pub body: String,
    /// GitHub's word on merging it into its base: `MERGEABLE`,
    /// `CONFLICTING` or `UNKNOWN` (not computed yet).
    pub mergeable: String,
}

/// One box run the gate starts: a job of the batch's merged manifests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub ext_job_id: String,
    /// `bench-remote` arguments: the job, its parameters, `branch=`, the id.
    pub args: Vec<String>,
    /// What each pull request asked of this run, so a red points at one.
    pub asks: Vec<Ask>,
}

/// One thing pull requests asked of a run: for a `test-crate` run, a test
/// target (`None`: every target of the crate) and a filter (`None`: the
/// whole target); for any other job, the job itself (both `None`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub target: Option<String>,
    pub filter: Option<String>,
    pub prs: BTreeSet<u64>,
}

impl Run {
    /// Every pull request that asked something of this run.
    pub fn prs(&self) -> BTreeSet<u64> {
        self.asks
            .iter()
            .flat_map(|a| a.prs.iter().copied())
            .collect()
    }
}

/// What the gate does with a batch, decided before anything moves: the
/// pull requests it takes with their manifests' jobs, and the ones it
/// leaves out with why. [`Plan::runs`] merges the jobs once the batch is
/// final.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub take: Vec<u64>,
    pub jobs: Vec<(u64, Vec<manifest::Job>)>,
    pub left_out: Vec<(u64, String)>,
    /// What the gate changed in the manifests (a job dropped, a guard
    /// added), for the report.
    pub notes: Vec<String>,
}

impl Plan {
    /// Leaves `number` out of the batch, with why.
    pub fn leave_out(&mut self, number: u64, why: String) {
        self.take.retain(|n| *n != number);
        self.jobs.retain(|(n, _)| *n != number);
        self.left_out.push((number, why));
    }

    /// The box runs of the pull requests taken, tested on `branch`
    /// ([`merge`]).
    pub fn runs(&self, branch: &str) -> Vec<Run> {
        let jobs: Vec<(u64, &[manifest::Job])> = self
            .jobs
            .iter()
            .filter(|(n, _)| self.take.contains(n))
            .map(|(n, j)| (*n, j.as_slice()))
            .collect();
        merge(&jobs, branch)
    }
}

/// The `test-crate` asks of one crate (and its other parameters, `src=`…):
/// per test target, who asked for the whole target, and each filter with
/// who asked for it.
#[derive(Default)]
struct CrateAsks {
    targets: Vec<TargetAsks>,
}

/// A test target (`None`: every target), who asked for it whole, and each
/// filter on it with who asked for it.
type TargetAsks = (Option<String>, BTreeSet<u64>, Vec<(String, BTreeSet<u64>)>);

/// A crate and its other `test-crate` parameters.
type CrateKey = (String, Vec<(String, String)>);

impl CrateAsks {
    fn target(&mut self, t: Option<String>) -> &mut TargetAsks {
        let i = if let Some(i) = self.targets.iter().position(|e| e.0 == t) {
            i
        } else {
            self.targets.push((t, BTreeSet::new(), Vec::new()));
            self.targets.len() - 1
        };
        &mut self.targets[i]
    }
}

/// The union of a batch's manifests as box runs on `branch`.
///
/// - A job other than `test-crate` (`check`, `lint`, `journey`,
///   `build-gui`, `i18n-extract`…) runs once per set of parameters, however
///   many manifests list it.
/// - `test-crate` lines are split into (crate, test target, filter) and
///   deduplicated (`@` and `::` are the same filter), so a guard every
///   manifest lists (`plugins::tests`) runs once. Then per crate at most
///   two runs: the targets asked whole (`test=a+b`, no filter: exactly
///   those targets), and the filtered targets with all their filters
///   (`test=a+b filter=x+y`: the Benchfile applies every filter to every
///   target given, a superset of what was asked, never less). A filter on a
///   target also asked whole is dropped: the whole run covers it. A line
///   without `test=` asked whole means the whole crate: one run.
/// - Ids are `gate-<batch>-<n>`, the batch from the branch (`gate/1-4`):
///   `gate-<pr>-<n>` for a batch of one, as before.
pub fn merge(jobs: &[(u64, &[manifest::Job])], branch: &str) -> Vec<Run> {
    // (crate, its other parameters) in first-seen order
    let mut crates: Vec<(CrateKey, CrateAsks)> = Vec::new();
    // other jobs: their arguments and who asked
    let mut others: Vec<(Vec<String>, BTreeSet<u64>)> = Vec::new();
    // the order runs come out in: a crate or another job, by first sight
    let mut order: Vec<(bool, usize)> = Vec::new();
    for (pr, list) in jobs {
        for job in *list {
            let param = |k: &str| {
                job.params
                    .iter()
                    .find(|(key, _)| key == k)
                    .map(|(_, v)| v.clone())
            };
            if job.name != "test-crate" {
                let mut args = vec![job.name.clone()];
                let mut params = job.params.clone();
                params.sort();
                args.extend(params.iter().map(|(k, v)| format!("{k}={v}")));
                if let Some(i) = others.iter().position(|(a, _)| *a == args) {
                    others[i].1.insert(*pr);
                } else {
                    others.push((args, BTreeSet::from([*pr])));
                    order.push((false, others.len() - 1));
                }
                continue;
            }
            let mut rest: Vec<(String, String)> = job
                .params
                .iter()
                .filter(|(k, _)| !["crate", "test", "filter"].contains(&k.as_str()))
                .cloned()
                .collect();
            rest.sort();
            let key = (param("crate").unwrap_or_default(), rest);
            let i = if let Some(i) = crates.iter().position(|(k, _)| *k == key) {
                i
            } else {
                crates.push((key, CrateAsks::default()));
                order.push((true, crates.len() - 1));
                crates.len() - 1
            };
            let targets: Vec<Option<String>> = match param("test") {
                Some(t) => t.split('+').map(|t| Some(t.to_string())).collect(),
                None => vec![None],
            };
            let filters: Vec<String> = param("filter")
                .map(|f| {
                    f.split('+')
                        .filter(|f| !f.is_empty())
                        .map(|f| f.replace('@', "::"))
                        .collect()
                })
                .unwrap_or_default();
            for t in targets {
                let entry = crates[i].1.target(t);
                if filters.is_empty() {
                    entry.1.insert(*pr);
                }
                for f in &filters {
                    match entry.2.iter_mut().find(|(g, _)| g == f) {
                        Some((_, prs)) => {
                            prs.insert(*pr);
                        }
                        None => entry.2.push((f.clone(), BTreeSet::from([*pr]))),
                    }
                }
            }
        }
    }

    let mut out: Vec<(Vec<String>, Vec<Ask>)> = Vec::new();
    for (is_crate, i) in order {
        if !is_crate {
            let (args, prs) = &others[i];
            out.push((
                args.clone(),
                vec![Ask {
                    target: None,
                    filter: None,
                    prs: prs.clone(),
                }],
            ));
            continue;
        }
        let ((krate, rest), asks) = &crates[i];
        let base = |test: Option<String>, filter: Option<String>| {
            let mut args = vec!["test-crate".to_string(), format!("crate={krate}")];
            args.extend(test.map(|t| format!("test={t}")));
            args.extend(filter.map(|f| format!("filter={f}")));
            args.extend(rest.iter().map(|(k, v)| format!("{k}={v}")));
            args
        };
        // every ask of the crate, for the report and a red's culprit
        let all_asks = |only: &dyn Fn(&Option<String>) -> bool| -> Vec<Ask> {
            let mut v = Vec::new();
            for (t, whole, filters) in asks.targets.iter().filter(|(t, ..)| only(t)) {
                if !whole.is_empty() {
                    v.push(Ask {
                        target: t.clone(),
                        filter: None,
                        prs: whole.clone(),
                    });
                }
                for (f, prs) in filters {
                    v.push(Ask {
                        target: t.clone(),
                        filter: Some(f.clone()),
                        prs: prs.clone(),
                    });
                }
            }
            v
        };
        let whole_crate = asks
            .targets
            .iter()
            .any(|(t, whole, _)| t.is_none() && !whole.is_empty());
        if whole_crate {
            out.push((base(None, None), all_asks(&|_| true)));
            continue;
        }
        let whole: Vec<String> = asks
            .targets
            .iter()
            .filter(|(_, w, _)| !w.is_empty())
            .filter_map(|(t, ..)| t.clone())
            .collect();
        let filtered: Vec<&Option<String>> = asks
            .targets
            .iter()
            .filter(|(t, w, f)| w.is_empty() && !f.is_empty() && t.is_some())
            .map(|(t, ..)| t)
            .collect();
        let every_target_filtered = asks
            .targets
            .iter()
            .any(|(t, _, f)| t.is_none() && !f.is_empty());
        if !whole.is_empty() {
            let names = whole.clone();
            out.push((
                base(Some(whole.join("+")), None),
                all_asks(&|t| t.as_ref().is_some_and(|t| names.contains(t))),
            ));
        }
        if every_target_filtered || !filtered.is_empty() {
            // a target asked whole is covered by the run above
            let keep = |t: &Option<String>| {
                t.is_none() || (filtered.contains(&t) && !whole.contains(t.as_ref().unwrap()))
            };
            let mut filters: Vec<String> = Vec::new();
            for (t, _, fs) in &asks.targets {
                if keep(t) {
                    for (f, _) in fs {
                        if !filters.contains(f) {
                            filters.push(f.clone());
                        }
                    }
                }
            }
            let test = (!every_target_filtered).then(|| {
                filtered
                    .iter()
                    .filter_map(|t| (*t).clone())
                    .collect::<Vec<_>>()
                    .join("+")
            });
            out.push((base(test, Some(filters.join("+"))), all_asks(&keep)));
        }
    }

    let batch = branch.trim_start_matches("gate/");
    out.into_iter()
        .enumerate()
        .map(|(n, (mut args, asks))| {
            let ext = format!("gate-{batch}-{}", n + 1);
            args.push(format!("branch={branch}"));
            args.push(format!("ext_job_id={ext}"));
            Run {
                ext_job_id: ext,
                args,
                asks,
            }
        })
        .collect()
}

/// The tests a nextest log reports failed, as `(binary id, test name)`:
/// `FAIL [ 0.01s] helios-gui plugins::tests::x` (a library), `helios-gui::it
/// import::y` (a test binary); a crash or a timeout counts as a failure.
pub fn failed_tests(log: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in log.lines() {
        let Some(at) = [
            "FAIL [",
            "SIGSEGV [",
            "SIGABRT [",
            "SIGKILL [",
            "TIMEOUT [",
            "ABORT [",
        ]
        .iter()
        .find_map(|k| line.find(k)) else {
            continue;
        };
        let Some(close) = line[at..].find(']') else {
            continue;
        };
        let mut rest = line[at + close + 1..].trim_start();
        // the counter newer nextest prints: `(  3/120)`
        if rest.starts_with('(')
            && let Some(end) = rest.find(')')
        {
            rest = rest[end + 1..].trim_start();
        }
        let mut words = rest.split_whitespace();
        if let (Some(binary), Some(test)) = (words.next(), words.next()) {
            let pair = (binary.to_string(), test.to_string());
            if !out.contains(&pair) {
                out.push(pair);
            }
        }
    }
    out
}

/// Whether a nextest log says its filters selected no test: nextest
/// prints `error: no tests to run` and exits 4. Cargo ran nothing, so the
/// red is the manifest's (a filter that matches no test), never a flake:
/// rerunning the target whole would pass and hide it.
pub fn no_tests_ran(log: &str) -> bool {
    log.contains("no tests to run")
}

/// The pull requests whose filters made the `test-crate` run `run` select
/// no test ([`no_tests_ran`]): every one that asked something of it (one
/// whose filter matched would have made it run that test). Empty for a run
/// that ran tests, or for another job.
pub fn matched_no_test(run: &Run, log: &str) -> Vec<u64> {
    if run.args.first().map(String::as_str) != Some("test-crate")
        || !failed_tests(log).is_empty()
        || !no_tests_ran(log)
    {
        return Vec::new();
    }
    run.prs().into_iter().collect()
}

/// Whether `ask` (on `krate`) selects the test `name` of `binary`.
fn asked_for(ask: &Ask, krate: &str, binary: &str, name: &str) -> bool {
    let target_ok = match ask.target.as_deref() {
        None => true,
        Some("lib") => binary == krate,
        // the desktop's suites are modules of one `it` binary
        Some(t) => {
            binary == format!("{krate}::{t}")
                || (binary == format!("{krate}::it") && name.starts_with(&format!("{t}::")))
        }
    };
    target_ok && ask.filter.as_deref().is_none_or(|f| name.contains(f))
}

/// Who a red run points at: `(pull requests, why)`. The failing tests the
/// log names are mapped to the asks that select them; when the log names
/// none (a build error, a timeout) or names one no ask selects, every pull
/// request of the run is a suspect, and the reason says so.
pub fn culprits(run: &Run, log: &str) -> (BTreeSet<u64>, String) {
    let krate = run
        .args
        .iter()
        .find_map(|a| a.strip_prefix("crate="))
        .unwrap_or("");
    let failed = if run.args[0] == "test-crate" {
        failed_tests(log)
    } else {
        Vec::new()
    };
    let mut prs = BTreeSet::new();
    let mut lines = Vec::new();
    let mut unmatched = false;
    for (binary, name) in &failed {
        let who: BTreeSet<u64> = run
            .asks
            .iter()
            .filter(|a| asked_for(a, krate, binary, name))
            .flat_map(|a| a.prs.iter().copied())
            .collect();
        if who.is_empty() {
            unmatched = true;
        }
        lines.push(format!("{binary} {name} → {}", list(&who)));
        prs.extend(who);
    }
    let empty = matched_no_test(run, log);
    if !empty.is_empty() {
        let mut asked: Vec<String> = Vec::new();
        for a in &run.asks {
            let what = match (&a.target, &a.filter) {
                (Some(t), Some(f)) => format!("test={t} filter={f}"),
                (None, Some(f)) => format!("filter={f}"),
                (Some(t), None) => format!("test={t}"),
                (None, None) => "the whole crate".into(),
            };
            asked.push(format!("{what} ({})", list(&a.prs)));
        }
        return (
            empty.iter().copied().collect(),
            format!(
                "no tests to run: `{}` matches no test ({}): fix the manifest's filter, a red, not a flake",
                request_of(&run.args).join(" "),
                asked.join("; ")
            ),
        );
    }
    if failed.is_empty() || unmatched {
        let all = run.prs();
        let why = if failed.is_empty() {
            "the log names no failing test".to_string()
        } else {
            format!("a failing test no filter selects ({})", lines.join("; "))
        };
        return (
            all.clone(),
            format!(
                "{why}: every pull request of this run is a suspect: {}",
                list(&all)
            ),
        );
    }
    (prs, lines.join("; "))
}

/// The failing tests the log of the red `run` names, with its crate; none
/// for a job other than `test-crate`.
pub fn failed_of(run: &Run, log: &str) -> Vec<FailedTest> {
    if run.args.first().map(String::as_str) != Some("test-crate") {
        return Vec::new();
    }
    let krate = run
        .args
        .iter()
        .find_map(|a| a.strip_prefix("crate="))
        .unwrap_or("");
    failed_tests(log)
        .into_iter()
        .map(|(binary, name)| FailedTest {
            krate: krate.to_string(),
            binary,
            name,
        })
        .collect()
}

/// The folder of the workspace crate named `krate` in the checkout
/// `work`, from its root: the `crates/`, `modules/` and `plugins/`
/// members whose `Cargo.toml` names it.
pub fn crate_dir(work: &Path, krate: &str) -> Option<String> {
    let wanted = format!("name = \"{krate}\"");
    let mut dirs = Vec::new();
    for top in ["crates", "modules", "plugins"] {
        let Ok(entries) = std::fs::read_dir(work.join(top)) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            dirs.push(p.clone());
            // plugins/<category>/<name>
            if let Ok(inner) = std::fs::read_dir(&p) {
                dirs.extend(inner.flatten().map(|i| i.path()));
            }
        }
    }
    dirs.into_iter().find_map(|d| {
        let toml = std::fs::read_to_string(d.join("Cargo.toml")).ok()?;
        toml.lines()
            .any(|l| l.trim() == wanted)
            .then(|| d.strip_prefix(work).ok()?.to_str().map(str::to_string))
            .flatten()
    })
}

/// The test target a nextest binary id is in `krate`: `lib` for the
/// library (`helios-gui`), `T` for a test binary (`helios-gui::it`);
/// `None` for another crate's.
fn target_of(krate: &str, binary: &str) -> Option<String> {
    if binary == krate {
        return Some("lib".into());
    }
    binary
        .strip_prefix(krate)?
        .strip_prefix("::")
        .map(str::to_string)
}

/// What the red `run` (its `log`) asks every later round of a train to
/// run again ([`Recheck`]): for a `test-crate` run, each failing test on
/// its own (`test-crate crate=<crate> test=<target> filter=<name>`), or,
/// when the log names none, the run's targets whole (its filter dropped);
/// any other job as it ran, but those the gate runs itself
/// ([`run_by_the_gate`]).
pub fn rechecks_of(run: &Run, log: &str) -> Vec<Recheck> {
    let request = request_of(&run.args);
    let Some(name) = request.first() else {
        return Vec::new();
    };
    let params: Vec<(String, String)> = request[1..]
        .iter()
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    if name != "test-crate" {
        let job = manifest::Job {
            name: name.clone(),
            params,
        };
        if run_by_the_gate(&job) {
            return Vec::new();
        }
        return vec![Recheck { job, test: None }];
    }
    let krate = params
        .iter()
        .find(|(k, _)| k == "crate")
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    let rest: Vec<(String, String)> = params
        .iter()
        .filter(|(k, _)| !["crate", "test", "filter"].contains(&k.as_str()))
        .cloned()
        .collect();
    let mut out: Vec<Recheck> = Vec::new();
    for (binary, test) in failed_tests(log) {
        let Some(target) = target_of(&krate, &binary) else {
            continue;
        };
        let mut params = vec![
            ("crate".to_string(), krate.clone()),
            ("test".to_string(), target),
            ("filter".to_string(), test.clone()),
        ];
        params.extend(rest.iter().cloned());
        let r = Recheck {
            job: manifest::Job {
                name: "test-crate".into(),
                params,
            },
            test: Some((binary, test)),
        };
        if !out.contains(&r) {
            out.push(r);
        }
    }
    // a run that selected no test: running its targets whole would pass
    // and call the manifest's dead filter a flake
    if out.is_empty() && !no_tests_ran(log) {
        out.push(Recheck {
            job: manifest::Job {
                name: "test-crate".into(),
                params: params.into_iter().filter(|(k, _)| k != "filter").collect(),
            },
            test: None,
        });
    }
    out
}

/// Whether one of `runs` runs what `recheck` asks: its failing test (a
/// `test-crate` run of the same crate and parameters whose targets hold
/// the test's binary and whose filters, if any, select its name), its
/// targets whole (no filter) when the name is unknown, or the same job
/// with the same parameters.
pub fn covers(runs: &[Run], recheck: &Recheck) -> bool {
    let mut args = vec![recheck.job.name.clone()];
    args.extend(recheck.job.params.iter().map(|(k, v)| format!("{k}={v}")));
    let want = request_of(&args);
    let get = |r: &[String], key: &str| {
        r.iter()
            .find_map(|p| p.strip_prefix(key))
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    let suite = |r: &[String]| -> Vec<String> {
        r.iter()
            .filter(|p| !p.starts_with("test=") && !p.starts_with("filter="))
            .cloned()
            .collect()
    };
    runs.iter().any(|run| {
        let have = request_of(&run.args);
        if recheck.job.name != "test-crate" {
            return have == want;
        }
        if have.first().map(String::as_str) != Some("test-crate") || suite(&have) != suite(&want) {
            return false;
        }
        let krate = get(&have, "crate=").unwrap_or_default();
        let targets = get(&have, "test=");
        let filters = get(&have, "filter=");
        match &recheck.test {
            Some((binary, name)) => {
                let target_ok = targets.is_none_or(|ts| {
                    ts.split('+').any(|t| {
                        let ask = Ask {
                            target: Some(t.to_string()),
                            filter: None,
                            prs: BTreeSet::new(),
                        };
                        asked_for(&ask, &krate, binary, name)
                    })
                });
                target_ok
                    && filters.is_none_or(|fs| {
                        fs.split('+')
                            .filter(|f| !f.is_empty())
                            .any(|f| name.contains(&f.replace('@', "::")))
                    })
            }
            None => {
                filters.is_none()
                    && match (targets, get(&want, "test=")) {
                        (None, _) => true,
                        (Some(_), None) => false,
                        (Some(have), Some(want)) => {
                            want.split('+').all(|w| have.split('+').any(|h| h == w))
                        }
                    }
            }
        }
    })
}

/// Adds to a round's jobs (`jobs`: each pull request of the round with its
/// manifest's jobs) each of `rechecks` their union on `branch` misses
/// ([`covers`]). The added job is asked by every pull request of the
/// round, so a red on it points at the round, as any red does. The report
/// lines, one per job added.
pub fn add_rechecks(
    jobs: &mut [(u64, Vec<manifest::Job>)],
    rechecks: &[Recheck],
    branch: &str,
) -> Vec<String> {
    let mut notes = Vec::new();
    for r in rechecks {
        let borrowed: Vec<(u64, &[manifest::Job])> =
            jobs.iter().map(|(n, j)| (*n, j.as_slice())).collect();
        if covers(&merge(&borrowed, branch), r) {
            continue;
        }
        for (_, list) in jobs.iter_mut() {
            list.push(r.job.clone());
        }
        let line = crate::guards::line(&r.job);
        notes.push(match &r.test {
            Some((binary, name)) => {
                format!("added `{line}`: no job of this round ran {binary} {name}, red earlier")
            }
            None if r.unnamed() => format!(
                "added `{line}`: no job of this round ran it whole, red earlier (its log named no failing test)"
            ),
            None => format!("added `{line}`: red earlier, not in this round's jobs"),
        });
    }
    notes
}

fn list(prs: &BTreeSet<u64>) -> String {
    if prs.is_empty() {
        return "none".into();
    }
    prs.iter()
        .map(|n| format!("#{n}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The report lines saying who asked what of `run`.
pub fn asks_report(run: &Run) -> Vec<String> {
    run.asks
        .iter()
        .map(|a| {
            let what = match (&a.target, &a.filter) {
                (None, None) if run.args[0] != "test-crate" => "the job".to_string(),
                (t, f) => format!(
                    "{} {}",
                    t.as_deref().unwrap_or("every target"),
                    f.as_deref().unwrap_or("(whole)")
                ),
            };
            format!("{what}: {}", list(&a.prs))
        })
        .collect()
}

/// The plan for `prs`, each manifest read against one `benchfile`.
#[cfg(test)]
pub fn plan(prs: &[Pr], benchfile: &str) -> Plan {
    plan_with(prs, |_| benchfile.to_string())
}

/// The jobs the gate runs itself on every batch: a manifest that lists
/// them would run them twice. `check` on a crate is part of the gate's
/// check of the whole workspace; another checkout (`src=egui-pop`) is not.
pub fn run_by_the_gate(job: &manifest::Job) -> bool {
    ["check", "build-gui"].contains(&job.name.as_str())
        && job
            .params
            .iter()
            .all(|(k, v)| (k == "crate" && job.name == "check") || (k == "src" && v == "helios"))
}

/// The plan for `prs`, each manifest read against the Benchfile
/// `benchfile_for` gives for its pull request (its branch's, so a job the
/// pull request adds is known). The `check` and `build-gui` jobs the gate
/// runs itself are dropped ([`run_by_the_gate`]), with a note.
pub fn plan_with(prs: &[Pr], benchfile_for: impl Fn(&Pr) -> String) -> Plan {
    let mut plan = Plan::default();
    for pr in prs {
        if pr.base != "next" {
            plan.left_out
                .push((pr.number, format!("targets `{}`, not `next`", pr.base)));
            continue;
        }
        match manifest::parse(&pr.body, &benchfile_for(pr)) {
            Err(problems) => plan
                .left_out
                .push((pr.number, format!("manifest: {}", problems.join("; ")))),
            Ok(Manifest::Nothing { .. }) => plan.take.push(pr.number),
            Ok(Manifest::Jobs { mut jobs, .. }) => {
                plan.take.push(pr.number);
                jobs.retain(|j| {
                    let drop = run_by_the_gate(j);
                    if drop {
                        plan.notes.push(format!(
                            "#{}: `{}` dropped, the gate runs it",
                            pr.number,
                            crate::guards::line(j)
                        ));
                    }
                    !drop
                });
                plan.jobs.push((pr.number, jobs));
            }
        }
    }
    plan
}

/// Adds to each taken pull request's jobs the registry guards its diff
/// (`diff_of`, `None` when unknown) calls for and its manifest misses
/// (`guards.rs`), each with a note, so a narrow manifest cannot skip one.
pub fn add_guards(plan: &mut Plan, diff_of: impl Fn(u64) -> Option<String>) {
    for number in plan.take.clone() {
        let Some(diff) = diff_of(number) else {
            plan.notes
                .push(format!("#{number}: registry guards not checked (no diff)"));
            continue;
        };
        let i = if let Some(i) = plan.jobs.iter().position(|(n, _)| *n == number) {
            i
        } else {
            plan.jobs.push((number, Vec::new()));
            plan.jobs.len() - 1
        };
        for m in crate::guards::missing(&plan.jobs[i].1, &diff) {
            plan.notes.push(format!(
                "#{number}: added the registry guard `{}` (it adds {}: {})",
                crate::guards::line(&m.job),
                m.what,
                m.evidence
            ));
            plan.jobs[i].1.push(m.job);
        }
    }
}

/// The box name of a batch's desktop build. It carries the batch, so two
/// gates running at once (two testers) do not replace each other's build:
/// a job submitted under a name the box holds cancels the one there.
pub fn build_ext_job_id(temp: &str) -> String {
    crate::remote::clean_ext_job_id(&format!("gate-build-{}", temp.trim_start_matches("gate/")))
}

/// The temporary branch a batch is tested on.
pub fn temp_branch(numbers: &[u64]) -> String {
    let ids: Vec<String> = numbers.iter().map(u64::to_string).collect();
    format!("gate/{}", ids.join("-"))
}

/// The GitHub workflow whose jobs must all be green before a merge
/// (docs/next.md, step 5).
pub const PR_LINT: &str = "pr-lint";

/// What a pull request's `pr-lint` jobs say, from `gh pr checks <n>
/// --json name,state,workflow,bucket`: `None` when all are green, else why
/// it waits (its failed jobs, then those still running).
pub fn pr_lint_verdict(checks: &str) -> Option<String> {
    let v: serde_json::Value = match serde_json::from_str(checks) {
        Ok(v) => v,
        Err(e) => return Some(format!("`{PR_LINT}` checks unreadable: {e}")),
    };
    let jobs: Vec<&serde_json::Value> = v
        .as_array()
        .map(|a| a.iter().filter(|c| c["workflow"] == PR_LINT).collect())
        .unwrap_or_default();
    if jobs.is_empty() {
        return Some(format!("`{PR_LINT}` has not run yet"));
    }
    let named = |buckets: &[&str]| -> Vec<String> {
        jobs.iter()
            .filter(|c| buckets.contains(&c["bucket"].as_str().unwrap_or("")))
            .map(|c| format!("`{}`", c["name"].as_str().unwrap_or("?")))
            .collect()
    };
    let failed = named(&["fail", "cancel"]);
    let pending = named(&["pending"]);
    let mut why = Vec::new();
    if !failed.is_empty() {
        why.push(format!("`{PR_LINT}` red: {}", failed.join(", ")));
    }
    if !pending.is_empty() {
        why.push(format!("`{PR_LINT}` still running: {}", pending.join(", ")));
    }
    (!why.is_empty()).then(|| why.join("; "))
}

/// Leaves out of `plan` each taken pull request whose `pr-lint` is not
/// green. `checks` gives a pull request's `gh pr checks` JSON ([`gh_checks`]
/// outside tests).
pub fn leave_out_red_pr_lint(plan: &mut Plan, checks: impl Fn(u64) -> Result<String, String>) {
    for number in plan.take.clone() {
        let why = match checks(number) {
            Ok(json) => pr_lint_verdict(&json),
            Err(e) => Some(format!("`{PR_LINT}` checks not read: {e}")),
        };
        if let Some(why) = why {
            plan.leave_out(number, why);
        }
    }
}

/// A pull request's checks, as `gh pr checks` gives them. gh exits
/// non-zero while a check fails or runs; its JSON still says which.
pub fn gh_checks(number: u64) -> Result<String, String> {
    let out = Command::new("gh")
        .args([
            "pr",
            "checks",
            &number.to_string(),
            "--json",
            "name,state,workflow,bucket",
        ])
        .output()
        .map_err(|e| format!("cannot run gh: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if stdout.starts_with('[') {
        Ok(stdout)
    } else {
        Err(format!(
            "#{number}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

fn pr(number: u64) -> Result<Pr, String> {
    let out = Command::new("gh")
        .args([
            "pr",
            "view",
            &number.to_string(),
            "--json",
            "headRefName,baseRefName,title,body,mergeable",
        ])
        .output()
        .map_err(|e| format!("cannot run gh: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "#{number}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let v: serde_json::Value =
        serde_json::from_slice(&out.stdout).map_err(|e| format!("#{number}: {e}"))?;
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    Ok(Pr {
        number,
        branch: s("headRefName"),
        base: s("baseRefName"),
        title: s("title"),
        body: s("body"),
        mergeable: s("mergeable"),
    })
}

pub fn run(root: &Path, args: &[&str]) -> Option<ExitCode> {
    let result = match crate::train::parse_args(args)? {
        Mode::Single(n) => gate(root, &[n]),
        Mode::Train { prs, reruns, rerun } => train(root, &prs, reruns, !rerun),
    };
    Some(match result {
        Ok(report) => {
            println!("{report}");
            ExitCode::SUCCESS
        }
        Err(report) => {
            eprintln!("{report}");
            ExitCode::from(1)
        }
    })
}

/// Uploads `file` as the box's Benchfile for `branch`.
fn upload_benchfile(root: &Path, branch: &str, file: &Path) -> Result<(), String> {
    let bench = crate::remote::Bench::configure(root)?;
    let input = std::fs::File::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let status = bench
        .ssh(10, &["config", "benchfile", branch])
        .stdin(input)
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "the box refused the Benchfile for {branch} ({status})"
        ))
    }
}

/// Drops the Benchfile uploaded for `branch`.
fn forget_benchfile(root: &Path, branch: &str) -> Result<(), String> {
    let bench = crate::remote::Bench::configure(root)?;
    bench
        .ssh(10, &["config", "benchfile", "rm", branch])
        .status()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// What the gate knows once its pull requests are read and checked: the
/// worktree it merges in, `next`'s head it started from, the pull
/// requests, their heads, and the plan.
struct Prepared {
    work: PathBuf,
    exe: PathBuf,
    base: String,
    prs: Vec<Pr>,
    heads: BTreeMap<u64, String>,
    plan: Plan,
}

/// Reads the pull requests and leaves out those that cannot go: a wrong
/// base or manifest, a red `pr-lint`, a red own `check`; for a train, also
/// one GitHub calls conflicting, and a cross-cutting one is widened.
fn prepare(root: &Path, numbers: &[u64], train: bool) -> Result<Prepared, String> {
    let benchfile = std::fs::read_to_string(root.join("tools/bench/Benchfile")).unwrap_or_default();
    // A worktree of its own, so the caller's checkout is left alone.
    let work = root.join("target/gate");
    git(root, &["fetch", "-q", "origin", "next", "main"])?;
    gate_worktree(root, &work, "origin/next")?;
    git(&work, &["fetch", "-q", "origin", "next"])?;
    git(&work, &["checkout", "-q", "--detach", "origin/next"])?;
    let base = git(&work, &["rev-parse", "HEAD"])?;

    let prs: Vec<Pr> = numbers.iter().map(|n| pr(*n)).collect::<Result<_, _>>()?;
    // Each pull request's head, fetched once: its manifest is read against
    // its own Benchfile, and its diff from next gives the registry guards.
    let mut heads = BTreeMap::new();
    for p in &prs {
        if git(&work, &["fetch", "-q", "origin", &p.branch]).is_ok()
            && let Ok(sha) = git(&work, &["rev-parse", "FETCH_HEAD"])
        {
            heads.insert(p.number, sha);
        }
    }
    let mut plan = plan_with(&prs, |p| {
        heads
            .get(&p.number)
            .and_then(|sha| git(&work, &["show", &format!("{sha}:tools/bench/Benchfile")]).ok())
            .unwrap_or_else(|| benchfile.clone())
    });
    if train {
        crate::train::widen_cross_cutting(&mut plan, &prs);
    }
    add_guards(&mut plan, |n| {
        let sha = heads.get(&n)?;
        manifest::diff(&work, "origin/next", sha).ok()
    });
    for note in &plan.notes {
        eprintln!("gate: {note}");
    }
    // A red or pending `pr-lint` (the English catalogue, the linters) is
    // never merged: leave it out before the box spends a build on it.
    leave_out_red_pr_lint(&mut plan, gh_checks);
    if train {
        crate::train::leave_out_conflicting(&mut plan, &prs);
    }

    // Each pull request's own `check` (clippy, every lint at once) first,
    // side by side on its own branch: one that fails is left out with its
    // lints, so it cannot turn the whole batch red.
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let checks: Vec<_> = prs
        .iter()
        .filter(|p| plan.take.contains(&p.number))
        .enumerate()
        .map(|(i, p)| {
            if i > 0 {
                std::thread::sleep(std::time::Duration::from_secs(2));
            }
            let child = Command::new(&exe)
                .args([
                    "bench-remote",
                    "check",
                    &format!("branch={}", p.branch),
                    &format!("ext_job_id=gate-check-{}", p.number),
                ])
                .current_dir(root)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn();
            (p.number, child)
        })
        .collect();
    for (number, child) in checks {
        let failed = match child.and_then(std::process::Child::wait_with_output) {
            Ok(o) if o.status.success() => None,
            Ok(o) => {
                let text = String::from_utf8_lossy(&o.stdout).to_string()
                    + &String::from_utf8_lossy(&o.stderr);
                let lints: Vec<&str> = text
                    .lines()
                    .filter(|l| l.contains(": warning:") || l.contains(": error"))
                    .take(10)
                    .collect();
                Some(if lints.is_empty() {
                    text.lines()
                        .rev()
                        .find(|l| l.contains("gate-check"))
                        .unwrap_or("no output")
                        .to_string()
                } else {
                    lints.join("\n    ")
                })
            }
            Err(e) => Some(format!("not started: {e}")),
        };
        if let Some(why) = failed {
            plan.leave_out(number, format!("its own check failed:\n    {why}"));
        }
    }
    Ok(Prepared {
        work,
        exe,
        base,
        prs,
        heads,
        plan,
    })
}

/// Makes `work` a live worktree of `root`, added at `at` when it is not
/// one. A gate killed mid-run can leave it stale: its folder deleted while
/// git still lists it (`worktree add` then refuses the path), or a folder
/// that is no worktree of `root`. Either is removed and pruned first, so
/// the next gate starts instead of failing until someone runs
/// `git worktree prune`.
fn gate_worktree(root: &Path, work: &Path, at: &str) -> Result<(), String> {
    let path = work
        .to_str()
        .ok_or("the gate's worktree path is not UTF-8")?;
    // a plain folder inside the checkout answers with the checkout's own
    // top level: only a worktree answers with its own path
    let live = work.exists()
        && git(work, &["rev-parse", "--show-toplevel"])
            .ok()
            .and_then(|top| std::fs::canonicalize(top).ok())
            .is_some_and(|top| std::fs::canonicalize(work).is_ok_and(|w| w == top));
    if live {
        return Ok(());
    }
    let registered = git(root, &["worktree", "list", "--porcelain"])
        .unwrap_or_default()
        .lines()
        .any(|l| l.strip_prefix("worktree ") == Some(path));
    if registered || work.exists() {
        eprintln!("gate: {path} is a stale worktree, removing it");
        let _ = git(root, &["worktree", "remove", "--force", path]);
        if work.exists() {
            std::fs::remove_dir_all(work).map_err(|e| format!("cannot remove {path}: {e}"))?;
        }
    }
    git(root, &["worktree", "prune"])?;
    git(root, &["worktree", "add", "-q", "--detach", path, at]).map(|_| ())
}

/// Resets the gate's worktree to `origin/next` and merges `take`'s
/// branches on it in order (`--no-ff`): the pull requests merged, and
/// those that did not with git's error.
fn assemble(prep: &Prepared, take: &[u64]) -> Result<MergeResult, String> {
    let work = &prep.work;
    git(work, &["fetch", "-q", "origin", "next"])?;
    git(work, &["checkout", "-q", "--detach", "origin/next"])?;
    let mut merged = Vec::new();
    let mut conflicts = Vec::new();
    for p in prep.prs.iter().filter(|p| take.contains(&p.number)) {
        let head = if let Some(sha) = prep.heads.get(&p.number) {
            sha.clone()
        } else {
            git(work, &["fetch", "-q", "origin", &p.branch])?;
            "FETCH_HEAD".to_string()
        };
        let msg = format!(
            "Merge pull request #{} from {}\n\n{}",
            p.number, p.branch, p.title
        );
        if let Err(e) = git(work, &["merge", "-q", "--no-ff", "-m", &msg, &head]) {
            let _ = git(work, &["merge", "--abort"]);
            conflicts.push((p.number, e));
        } else {
            merged.push(p.number);
        }
    }
    Ok((merged, conflicts))
}

/// The pull requests merged on a branch, and those that did not with why.
type MergeResult = (Vec<u64>, Vec<(u64, String)>);

/// What a round on the box gave.
struct Executed {
    tested: String,
    report: String,
    /// The pull requests the red runs point at.
    red: BTreeSet<u64>,
    red_runs: Vec<RedRun>,
    /// The desktop build's outputs; `None` when it failed.
    desktop: Option<PathBuf>,
    own_benchfile: bool,
}

/// Pushes the worktree's head as `temp` and runs `runs` on it side by
/// side, beside the desktop build `build_id`; the report of each run.
fn execute(
    root: &Path,
    prep: &Prepared,
    temp: &str,
    runs: &[Run],
    build_id: &str,
) -> Result<Executed, String> {
    let work = &prep.work;
    let exe = &prep.exe;
    let mut report = String::new();
    let tested = git(work, &["rev-parse", "HEAD"])?;
    git(
        work,
        &[
            "push",
            "-q",
            "-f",
            "origin",
            &format!("HEAD:refs/heads/{temp}"),
        ],
    )?;
    // The box reads the default Benchfile (main's) for a branch it has none
    // for: a job only next declares would be refused. Upload the tested
    // Benchfile under the temporary branch when it differs from main's.
    let tested_benchfile = git(work, &["show", "HEAD:tools/bench/Benchfile"]).unwrap_or_default();
    let main_benchfile =
        git(work, &["show", "origin/main:tools/bench/Benchfile"]).unwrap_or_default();
    let own_benchfile = tested_benchfile != main_benchfile;
    if own_benchfile {
        let path = work.join("tools/bench/Benchfile");
        upload_benchfile(root, temp, &path)?;
    }

    // Run the jobs side by side: spawned together, then waited on. The
    // desktop build of the tested commit runs beside them, so a green round
    // brings back the programs to install (`install-dev --from`).
    let build = Command::new(exe)
        .args([
            "bench-remote",
            "build-gui",
            &format!("branch={temp}"),
            &format!("ext_job_id={build_id}"),
        ])
        .current_dir(root)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn();
    let children: Vec<_> = runs
        .iter()
        .enumerate()
        .map(|(i, r)| {
            // Spaced out: a burst of ssh connections is refused by the box's
            // sshd (MaxStartups), and the refused job is never submitted.
            if i > 0 {
                std::thread::sleep(std::time::Duration::from_secs(2));
            }
            Command::new(exe)
                .arg("bench-remote")
                .args(&r.args)
                .current_dir(root)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|c| c.and_then(std::process::Child::wait_with_output))
        .collect();
    let mut red = BTreeSet::new();
    let mut red_runs = Vec::new();
    for (r, out) in runs.iter().zip(children) {
        let (ok, line, text) = match out {
            Ok(o) => {
                let text = String::from_utf8_lossy(&o.stdout).to_string()
                    + &String::from_utf8_lossy(&o.stderr);
                let line = text
                    .lines()
                    .rev()
                    .find(|l| l.contains(&r.ext_job_id))
                    // No line names the job: it was never submitted; say why.
                    .or_else(|| text.lines().rev().find(|l| !l.trim().is_empty()))
                    .unwrap_or("no output")
                    .to_string();
                (o.status.success() && !line.contains(" exit "), line, text)
            }
            Err(e) => (false, e.to_string(), String::new()),
        };
        let _ = writeln!(
            report,
            "{} {}: {}",
            list(&r.prs()),
            if ok { "ok" } else { "RED" },
            line
        );
        for ask in asks_report(r) {
            let _ = writeln!(report, "    {ask}");
        }
        if !ok {
            let (who, why) = culprits(r, &text);
            let _ = writeln!(report, "    red points at {}: {why}", list(&who));
            red.extend(who);
            red_runs.push(RedRun {
                job: line,
                request: request_of(&r.args),
                why,
                rechecks: rechecks_of(r, &text),
                tests: failed_of(r, &text),
                matched_no_test: matched_no_test(r, &text),
            });
        }
    }

    // The desktop build: its outputs' folder when it built, else red.
    let desktop = match build.and_then(std::process::Child::wait_with_output) {
        Ok(o) if o.status.success() => {
            let text = String::from_utf8_lossy(&o.stdout).to_string()
                + &String::from_utf8_lossy(&o.stderr);
            text.lines()
                .filter_map(|l| l.split("results in ").nth(1))
                .next_back()
                .map(|dir| Path::new(dir.trim()).join("out"))
        }
        Ok(o) => {
            let text = String::from_utf8_lossy(&o.stdout).to_string()
                + &String::from_utf8_lossy(&o.stderr);
            let line = text
                .lines()
                .rev()
                .find(|l| l.contains("gate-build"))
                .unwrap_or("no output");
            let _ = writeln!(report, "desktop build RED: {line}");
            None
        }
        Err(e) => {
            let _ = writeln!(report, "desktop build RED: not started: {e}");
            None
        }
    };
    if desktop.is_none() {
        red_runs.push(RedRun {
            job: "the desktop build (build-gui)".into(),
            request: vec!["build-gui".into()],
            why: "it failed: every pull request of the round is a suspect".into(),
            rechecks: Vec::new(),
            tests: Vec::new(),
            matched_no_test: Vec::new(),
        });
    }
    Ok(Executed {
        tested,
        report,
        red,
        red_runs,
        desktop,
        own_benchfile,
    })
}

/// Why a green round did not move `next`.
enum LandError {
    /// `next` moved during the run: gate again.
    Moved,
    Git(String),
}

/// Fast-forwards `next` to `tested` (refused if `next` moved meanwhile)
/// and deletes the merged pull requests' branches; GitHub then marks them
/// merged.
fn land(root: &Path, prep: &Prepared, tested: &str, merged: &[u64]) -> Result<(), LandError> {
    let work = &prep.work;
    if !work.is_dir() {
        return Err(LandError::Git(format!(
            "the gate's worktree {} vanished during the run",
            work.display()
        )));
    }
    git(work, &["fetch", "-q", "origin", "next"]).map_err(LandError::Git)?;
    if git(
        work,
        &["merge-base", "--is-ancestor", "origin/next", tested],
    )
    .is_err()
    {
        return Err(LandError::Moved);
    }
    git(
        work,
        &["push", "-q", "origin", &format!("{tested}:refs/heads/next")],
    )
    .map_err(LandError::Git)?;
    for p in prep.prs.iter().filter(|p| merged.contains(&p.number)) {
        let _ = git(root, &["push", "-q", "origin", "--delete", &p.branch]);
    }
    Ok(())
}

/// Runs the gate from the checkout `root`; the report either way.
fn gate(root: &Path, numbers: &[u64]) -> Result<String, String> {
    let temp = temp_branch(numbers);
    let mut prep = prepare(root, numbers, false)?;
    let base = prep.base.clone();
    let mut report = String::new();

    // Merge the taken branches on the temporary branch.
    let (merged, conflicts) = assemble(&prep, &prep.plan.take.clone())?;
    for (n, e) in conflicts {
        prep.plan
            .left_out
            .push((n, format!("does not merge into next: {e}")));
    }
    let plan = &mut prep.plan;
    plan.take.retain(|n| merged.contains(n));
    plan.jobs.retain(|(n, _)| merged.contains(n));
    // The union of the manifests, deduplicated and one run per crate's
    // test binary (`merge`), once the batch is final.
    let runs = plan.runs(&temp);
    for note in &plan.notes {
        let _ = writeln!(report, "{note}");
    }
    for (n, why) in &plan.left_out {
        let _ = writeln!(report, "left out #{n}: {why}");
    }
    if plan.take.is_empty() {
        return Err(format!("{report}nothing to test"));
    }
    let ex = execute(root, &prep, &temp, &runs, &build_ext_job_id(&temp))?;
    report.push_str(&ex.report);
    let tested = ex.tested;
    let own_benchfile = ex.own_benchfile;
    let drop_temp = || {
        let _ = git(root, &["push", "-q", "origin", "--delete", &temp]);
        if own_benchfile {
            let _ = forget_benchfile(root, &temp);
        }
        crate::remote::drop_branch_target(root, &temp);
    };
    let red = ex.red;
    let desktop = ex.desktop;
    if red.is_empty() && desktop.is_none() {
        drop_temp();
        let _ = writeln!(
            report,
            "red: the desktop build of the batch — next stays at {}",
            &base[..8]
        );
        return Err(report);
    }

    if !red.is_empty() {
        drop_temp();
        let _ = writeln!(
            report,
            "red: {} — next stays at {}; fix the pull request's branch (mechanical) or send it back, then gate again",
            red.iter()
                .map(|n| format!("#{n}"))
                .collect::<Vec<_>>()
                .join(", "),
            &base[..8]
        );
        return Err(report);
    }
    // Green: next fast-forwards to what was tested, unless it moved meanwhile.
    match land(root, &prep, &tested, &prep.plan.take) {
        Ok(()) => {}
        Err(LandError::Moved) => {
            drop_temp();
            return Err(format!(
                "{report}green, but next moved during the run: gate the same pull requests again"
            ));
        }
        Err(LandError::Git(e)) => return Err(e),
    }
    let _ = writeln!(report, "green: next is now {}", &tested[..8]);
    drop_temp();
    if let Some(dir) = &desktop {
        let _ = writeln!(
            report,
            "desktop build of next {}: cargo xtask install-dev --home --from {}",
            &tested[..8],
            dir.display()
        );
    }
    Ok(report)
}

/// The parameters that only say where or as what a run goes, not what it
/// tests: left out when runs of one job are compared.
const RUN_ONLY: [&str; 4] = ["branch", "ext_job_id", "benchfile", "priority"];

/// A run's job and what it tests, from its `bench-remote` arguments: the
/// job, then its parameters sorted, without [`RUN_ONLY`] ones and flags.
pub fn request_of(args: &[String]) -> Vec<String> {
    let mut it = args.iter().filter(|a| !a.starts_with("--"));
    let Some(job) = it.next() else {
        return Vec::new();
    };
    let mut params: Vec<String> = it
        .filter(|a| {
            a.split_once('=')
                .is_some_and(|(k, _)| !RUN_ONLY.contains(&k))
        })
        .cloned()
        .collect();
    params.sort();
    let mut v = vec![job.clone()];
    v.extend(params);
    v
}

/// A line of the box's `list`: `<id>  <state>  job <name> k=v…  [notes]`;
/// its id, state, branch and request (as [`request_of`] gives it).
fn list_entry(line: &str) -> Option<(&str, &str, String, Vec<String>)> {
    let (head, rest) = line.split_once("  job ")?;
    let mut h = head.split_whitespace();
    let id = h.next()?;
    let state = head[id.len()..].trim();
    let words: Vec<String> = rest
        .split_whitespace()
        .take_while(|w| !w.starts_with('['))
        .map(str::to_string)
        .collect();
    let branch = words
        .iter()
        .find_map(|w| w.strip_prefix("branch="))
        .unwrap_or("")
        .to_string();
    Some((id, state, branch, request_of(&words)))
}

/// `request` without its `filter=`: a run of the whole suite.
fn unfiltered(request: &[String]) -> Vec<String> {
    request
        .iter()
        .filter(|p| !p.starts_with("filter="))
        .cloned()
        .collect()
}

/// `next`'s own last result on the job `request`, at `next_head`:
/// - a failure recorded on this machine (`failures`, the
///   `bench-remote` history) of that job whose log checked Helios out at
///   `next_head`: red on next's current head;
/// - else the newest finished run of that job with `branch=next` in the
///   box's `list`: its exit says; a green run of the whole suite (no
///   `filter=`) also proves a filtered one green;
/// - else unknown.
pub fn baseline_from(
    list: &str,
    failures: &[serde_json::Value],
    request: &[String],
    next_head: &str,
) -> Baseline {
    let Some(job) = request.first() else {
        return Baseline::Unknown("no job".into());
    };
    let short = &next_head[..next_head.len().min(12)];
    if short.len() == 12 {
        let at = format!(" at {short}");
        for f in failures.iter().rev() {
            if f["job"].as_str() != Some(job.as_str()) {
                continue;
            }
            let mut args = vec![job.clone()];
            if let Some(params) = f["params"].as_object() {
                args.extend(
                    params
                        .iter()
                        .map(|(k, v)| format!("{k}={}", v.as_str().unwrap_or(""))),
                );
            }
            let on_head = f["errors"].as_array().is_some_and(|e| {
                e.iter().filter_map(|l| l.as_str()).any(|l| {
                    l.starts_with("bench: checkout helios:") && l.trim_end().ends_with(&at)
                })
            });
            if on_head && request_of(&args) == request {
                return Baseline::Red(format!(
                    "box job {} on next {}",
                    f["id"].as_str().unwrap_or("?"),
                    &short[..8]
                ));
            }
        }
    }
    let whole = unfiltered(request);
    for line in list.lines() {
        let Some((id, state, branch, req)) = list_entry(line) else {
            continue;
        };
        if branch != "next" || !state.starts_with("exit ") {
            continue;
        }
        let green = state.split_whitespace().nth(1) == Some("0");
        if req == request {
            let at = format!("box job {id} on next");
            return if green {
                Baseline::Green(at)
            } else {
                Baseline::Red(at)
            };
        }
        if green && req == whole && req.len() < request.len() {
            return Baseline::Green(format!("box job {id}, the whole suite, on next"));
        }
    }
    Baseline::Unknown(format!(
        "no run of {} on next in the box's list nor in this machine's failures",
        request.join(" ")
    ))
}

/// Renames a round's runs `<label>-<n>` on the box, so the rounds of one
/// train branch keep their logs apart.
fn relabel(runs: &mut [Run], label: &str) {
    for (i, r) in runs.iter_mut().enumerate() {
        let ext = crate::remote::clean_ext_job_id(&format!("{label}-{}", i + 1));
        for a in r.args.iter_mut().filter(|a| a.starts_with("ext_job_id=")) {
            *a = format!("ext_job_id={ext}");
        }
        r.ext_job_id = ext;
    }
}

/// The train's git, gh and box work: every round on one branch
/// `gate/train-<stamp>` (its box target cache stays warm), force-pushed
/// from the advancing `next`.
struct BoxRig<'a> {
    root: &'a Path,
    prep: Prepared,
    temp: String,
    stamp: String,
    own_benchfile: bool,
    pushed: bool,
    /// The desktop build of the last green round.
    desktop: Option<PathBuf>,
    /// Each pull request's changed files, read once.
    changed: BTreeMap<u64, Vec<String>>,
}

impl Rig for BoxRig<'_> {
    fn round(&mut self, label: &str, prs: &[u64], rechecks: &[Recheck]) -> Round {
        let (merged, conflicts) = match assemble(&self.prep, prs) {
            Ok(m) => m,
            Err(e) => {
                return Round {
                    error: Some(e),
                    ..Round::default()
                };
            }
        };
        if merged.is_empty() {
            return Round {
                conflicts,
                ..Round::default()
            };
        }
        // every pull request of the round, those without jobs too: an
        // added recheck is asked by each
        let mut jobs: Vec<(u64, Vec<manifest::Job>)> = merged
            .iter()
            .map(|n| {
                let list = self
                    .prep
                    .plan
                    .jobs
                    .iter()
                    .find(|(m, _)| m == n)
                    .map(|(_, j)| j.clone())
                    .unwrap_or_default();
                (*n, list)
            })
            .collect();
        let added = add_rechecks(&mut jobs, rechecks, &self.temp);
        let borrowed: Vec<(u64, &[manifest::Job])> =
            jobs.iter().map(|(n, j)| (*n, j.as_slice())).collect();
        let mut runs = merge(&borrowed, &self.temp);
        let label = format!("gate-train-{}-{label}", self.stamp);
        relabel(&mut runs, &label);
        let build_id = crate::remote::clean_ext_job_id(&format!("{label}-build"));
        self.pushed = true;
        match execute(self.root, &self.prep, &self.temp, &runs, &build_id) {
            Err(e) => Round {
                merged,
                conflicts,
                error: Some(e),
                ..Round::default()
            },
            Ok(ex) => {
                self.own_benchfile |= ex.own_benchfile;
                if ex.red_runs.is_empty() {
                    self.desktop = ex.desktop;
                }
                let mut report = String::new();
                for l in &added {
                    let _ = writeln!(report, "{l}");
                }
                report.push_str(&ex.report);
                Round {
                    merged,
                    conflicts,
                    tested: ex.tested,
                    red: ex.red_runs,
                    report,
                    error: None,
                }
            }
        }
    }

    fn land(&mut self, round: &Round) -> Result<String, String> {
        match land(self.root, &self.prep, &round.tested, &round.merged) {
            Ok(()) => Ok(round.tested.clone()),
            Err(LandError::Moved) => Err("next moved during the run".into()),
            Err(LandError::Git(e)) => Err(e),
        }
    }

    fn baseline(&mut self, run: &RedRun) -> Baseline {
        let work = &self.prep.work;
        let head = git(work, &["fetch", "-q", "origin", "next"])
            .and_then(|_| git(work, &["rev-parse", "FETCH_HEAD"]));
        let head = match head {
            Ok(h) => h,
            Err(e) => return Baseline::Unknown(format!("next's head unknown: {e}")),
        };
        let list = crate::remote::Bench::configure(self.root)
            .ok()
            .and_then(|b| b.ssh(30, &["list"]).output().ok())
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
            .unwrap_or_default();
        baseline_from(
            &list,
            &crate::remote::read_failures(),
            &run.request,
            head.trim(),
        )
    }

    fn clean(&mut self) {
        if !self.pushed {
            return;
        }
        let _ = git(self.root, &["push", "-q", "origin", "--delete", &self.temp]);
        if self.own_benchfile {
            let _ = forget_benchfile(self.root, &self.temp);
        }
        crate::remote::drop_branch_target(self.root, &self.temp);
    }

    fn changed_files(&mut self, n: u64) -> Vec<String> {
        let prep = &self.prep;
        self.changed
            .entry(n)
            .or_insert_with(|| {
                prep.heads
                    .get(&n)
                    .and_then(|sha| {
                        git(
                            &prep.work,
                            &["diff", "--name-only", &format!("{}...{sha}", prep.base)],
                        )
                        .ok()
                    })
                    .map(|out| out.lines().map(str::to_string).collect())
                    .unwrap_or_default()
            })
            .clone()
    }

    fn test_source(&mut self, tested: &str, t: &FailedTest) -> Option<String> {
        let work = &self.prep.work;
        let dir = crate_dir(work, &t.krate)?;
        crate::train::test_source(&dir, t, |path| {
            git(work, &["cat-file", "-e", &format!("{tested}:{path}")]).is_ok()
        })
    }
}

/// A train's branch: `gate/train-<stamp>`.
fn train_branch(stamp: &str) -> String {
    format!("gate/train-{stamp}")
}

/// Runs a merge train (`train.rs`) from the checkout `root`.
fn train(root: &Path, numbers: &[u64], reruns: u32, by_file: bool) -> Result<String, String> {
    let prep = prepare(root, numbers, true)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
        .to_string();
    let temp = train_branch(&stamp);
    let take: Vec<u64> = numbers
        .iter()
        .filter(|n| prep.plan.take.contains(n))
        .copied()
        .collect();
    let dropped = prep.plan.left_out.clone();
    let mut report = String::new();
    for note in &prep.plan.notes {
        let _ = writeln!(report, "{note}");
    }
    let _ = writeln!(
        report,
        "train {temp}: {} from next {}",
        take.iter()
            .map(|n| format!("#{n}"))
            .collect::<Vec<_>>()
            .join(", "),
        &prep.base[..8]
    );
    if take.is_empty() {
        report.push_str(&crate::train::summary(
            numbers,
            &dropped,
            &crate::train::Outcome::default(),
        ));
        return Err(format!("{report}nothing to test"));
    }
    let mut rig = BoxRig {
        root,
        prep,
        temp,
        stamp,
        own_benchfile: false,
        pushed: false,
        desktop: None,
        changed: BTreeMap::new(),
    };
    let out = crate::train::drive(&mut rig, &take, reruns, by_file);
    report.push_str(&crate::train::summary(numbers, &dropped, &out));
    if let (Some(dir), Some(tested)) = (&rig.desktop, &out.last_green) {
        let _ = writeln!(
            report,
            "desktop build of next {}: cargo xtask install-dev --home --from {}",
            &tested[..tested.len().min(8)],
            dir.display()
        );
    }
    let all_merged = dropped.is_empty()
        && take
            .iter()
            .all(|n| matches!(out.fates.get(n), Some(Fate::Merged { .. })));
    if all_merged { Ok(report) } else { Err(report) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BF: &str = "[jobs.test-crate]\ncommand = \"\"\"cargo test -p ${crate} ${test:+--test $test} ${filter:-} ${branch}\"\"\"\n[jobs.i18n-extract]\ncommand = \"\"\"x\"\"\"\n";

    fn pr(number: u64, base: &str, body: &str) -> Pr {
        Pr {
            number,
            branch: format!("feat/{number}"),
            base: base.into(),
            title: format!("Change {number}"),
            body: body.into(),
            mergeable: "MERGEABLE".into(),
        }
    }

    #[test]
    fn a_stale_gate_worktree_is_pruned_and_added_again() {
        let top = std::env::temp_dir().join(format!("xtask-gate-wt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        std::fs::create_dir_all(&top).unwrap();
        let root = top.join("repo");
        git(&top, &["init", "-q", "repo"]).unwrap();
        for kv in ["user.name=t", "user.email=t@t", "commit.gpgsign=false"] {
            let (k, v) = kv.split_once('=').unwrap();
            git(&root, &["config", k, v]).unwrap();
        }
        std::fs::write(root.join("a.txt"), "a\n").unwrap();
        git(&root, &["add", "-A"]).unwrap();
        git(&root, &["commit", "-q", "-m", "first"]).unwrap();
        let work = root.join("target/gate");
        let is_live = || {
            git(&work, &["rev-parse", "--is-inside-work-tree"]).is_ok()
                && work.join("a.txt").exists()
        };

        gate_worktree(&root, &work, "HEAD").unwrap();
        assert!(is_live());
        // a live one is kept as it is
        std::fs::write(work.join("mark"), "").unwrap();
        gate_worktree(&root, &work, "HEAD").unwrap();
        assert!(work.join("mark").exists());
        // a killed gate's folder deleted, git still lists it: plain
        // `worktree add` refuses the path
        std::fs::remove_dir_all(&work).unwrap();
        let path = work.to_str().unwrap();
        assert!(git(&root, &["worktree", "add", "-q", "--detach", path, "HEAD"]).is_err());
        gate_worktree(&root, &work, "HEAD").unwrap();
        assert!(is_live());
        // a folder that is no worktree (its git link gone) is replaced
        std::fs::remove_file(work.join(".git")).unwrap();
        gate_worktree(&root, &work, "HEAD").unwrap();
        assert!(is_live() && !work.join("mark").exists());
        let _ = std::fs::remove_dir_all(&top);
    }

    #[test]
    fn the_plan_takes_valid_pull_requests_into_next_and_numbers_their_runs() {
        let prs = [
            pr(
                1,
                "next",
                "Tests:\n- test-crate crate=a test=lib\n- i18n-extract\nCoverage: x.\n",
            ),
            pr(2, "main", "Tests: none — docs\n"),
            pr(3, "next", "no manifest"),
            pr(4, "next", "Tests: none — docs\n"),
        ];
        let p = plan(&prs, BF);
        assert_eq!(p.take, [1, 4]);
        assert_eq!(p.left_out.len(), 2);
        assert!(p.left_out[0].1.contains("not `next`"));
        assert!(p.left_out[1].1.contains("manifest"));
        let runs = p.runs("gate/1-4");
        assert_eq!(runs.len(), 2);
        assert_eq!(
            runs[0].args,
            [
                "test-crate",
                "crate=a",
                "test=lib",
                "branch=gate/1-4",
                "ext_job_id=gate-1-4-1"
            ]
        );
        assert_eq!(runs[1].ext_job_id, "gate-1-4-2");
        // a batch of one keeps its ids
        assert_eq!(plan(&prs[..1], BF).runs("gate/1")[0].ext_job_id, "gate-1-1");
    }

    fn checks(catalogue: &str, linters: &str) -> String {
        format!(
            r#"[{{"name":"catalogue","state":"X","workflow":"pr-lint","bucket":"{catalogue}"}},
               {{"name":"linters","state":"X","workflow":"pr-lint","bucket":"{linters}"}},
               {{"name":"test","state":"SKIPPED","workflow":"ci","bucket":"fail"}}]"#
        )
    }

    #[test]
    fn a_pull_request_with_its_pr_lint_not_green_is_left_out() {
        // On 2026-11-25 five pull requests merged with `catalogue` red.
        assert_eq!(pr_lint_verdict(&checks("pass", "pass")), None);
        assert_eq!(pr_lint_verdict(&checks("pass", "skipping")), None);
        let red = pr_lint_verdict(&checks("fail", "pass")).unwrap();
        assert!(
            red.contains("`catalogue`") && !red.contains("linters"),
            "{red}"
        );
        let pending = pr_lint_verdict(&checks("pass", "pending")).unwrap();
        assert!(pending.contains("still running: `linters`"), "{pending}");
        assert!(pr_lint_verdict("[]").unwrap().contains("not run"));

        let body = "Tests:\n- test-crate crate=a test=lib\nCoverage: x.\n";
        let prs = [
            pr(1, "next", body),
            pr(2, "next", body),
            pr(3, "next", body),
            pr(4, "next", body),
        ];
        let mut p = plan(&prs, BF);
        leave_out_red_pr_lint(&mut p, |n| match n {
            1 => Ok(checks("pass", "pass")),
            2 => Ok(checks("fail", "pass")),
            3 => Ok(checks("pass", "pending")),
            _ => Err("gh: offline".into()),
        });
        assert_eq!(p.take, [1]);
        let runs = p.runs("gate/1-4");
        assert_eq!(
            runs.iter().map(Run::prs).collect::<Vec<_>>(),
            [BTreeSet::from([1])]
        );
        let why: Vec<(u64, &str)> = p.left_out.iter().map(|(n, w)| (*n, w.as_str())).collect();
        assert_eq!(why[0].0, 2);
        assert!(why[0].1.contains("red: `catalogue`"));
        assert_eq!(why[1].0, 3);
        assert!(why[1].1.contains("linters"));
        assert_eq!(why[2].0, 4);
        assert!(why[2].1.contains("offline"));
    }

    /// Batch 2 of 2026-11-27, its five manifests as their bodies gave them.
    fn batch_two() -> Vec<Pr> {
        let t = |lines: &str| format!("Tests:\n{lines}Coverage: x.\n");
        vec![
            pr(
                695,
                "next",
                &t(
                    "- test-crate crate=helios-gui test=lib filter=plugins::tests\n- test-crate crate=helios-gui test=lib filter=agent_preset::tests+agent_state::tests+privacy::tests+workflow_queue::tests+schemas::tests\n",
                ),
            ),
            pr(
                696,
                "next",
                &t(
                    "- test-crate crate=helios-node test=lib filter=workflow::\n- test-crate crate=helios-node test=lib filter=commands::tests\n- test-crate crate=helios-node test=workflow\n",
                ),
            ),
            pr(
                701,
                "next",
                &t(
                    "- test-crate crate=helios-connect test=lib filter=camera\n- test-crate crate=helios-node-core test=lib filter=settings\n- test-crate crate=helios-gui test=lib filter=config::tests+camera_icons::tests\n- test-crate crate=helios-gui test=it filter=import_camera::\n- test-crate crate=helios-gui test=lib filter=plugins::tests\n- test-crate crate=helios-node test=lib filter=commands@tests\n",
                ),
            ),
            pr(
                706,
                "next",
                &t(
                    "- test-crate crate=helios-gui test=lib filter=shell::activity_focus::tests+plugins::tests\n- test-crate crate=helios-gui test=activity_focus\n",
                ),
            ),
            pr(
                709,
                "next",
                &t("- test-crate crate=xtask filter=hud_bench\n"),
            ),
        ]
    }

    fn real_benchfile() -> String {
        std::fs::read_to_string(crate::root().join("tools/bench/Benchfile")).expect("the Benchfile")
    }

    fn args(run: &Run) -> String {
        run.args
            .iter()
            .filter(|a| !a.starts_with("branch=") && !a.starts_with("ext_job_id="))
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn a_batch_runs_each_crate_binary_once_and_each_guard_once() {
        let prs = batch_two();
        let p = plan(&prs, &real_benchfile());
        assert_eq!(p.take.len(), 5, "{:?}", p.left_out);
        let lines: usize = p.jobs.iter().map(|(_, j)| j.len()).sum();
        assert_eq!(lines, 14, "one job per line before");
        let runs = p.runs("gate/695-696-701-706-709");
        let got: Vec<String> = runs.iter().map(args).collect();
        assert_eq!(
            got,
            [
                "test-crate crate=helios-gui test=activity_focus",
                "test-crate crate=helios-gui test=lib+it filter=plugins::tests+agent_preset::tests+agent_state::tests+privacy::tests+workflow_queue::tests+schemas::tests+config::tests+camera_icons::tests+shell::activity_focus::tests+import_camera::",
                "test-crate crate=helios-node test=workflow",
                "test-crate crate=helios-node test=lib filter=workflow::+commands::tests",
                "test-crate crate=helios-connect test=lib filter=camera",
                "test-crate crate=helios-node-core test=lib filter=settings",
                "test-crate crate=xtask filter=hud_bench",
            ]
        );
        // the guards, asked three times and twice, run once each
        for guard in ["plugins::tests", "commands::tests"] {
            let n: usize = runs
                .iter()
                .map(|r| {
                    args(r).matches(&format!("={guard}")).count()
                        + args(r).matches(&format!("+{guard}")).count()
                })
                .sum();
            assert_eq!(n, 1, "{guard}");
        }
        assert_eq!(runs[0].ext_job_id, "gate-695-696-701-706-709-1");
        // each filter names who asked for it
        let gui = &runs[1];
        let plugins = gui
            .asks
            .iter()
            .find(|a| a.filter.as_deref() == Some("plugins::tests"))
            .unwrap();
        assert_eq!(plugins.prs, BTreeSet::from([695, 701, 706]));
        let commands = runs[3]
            .asks
            .iter()
            .find(|a| a.filter.as_deref() == Some("commands::tests"))
            .unwrap();
        assert_eq!(commands.prs, BTreeSet::from([696, 701]));
        assert_eq!(gui.prs(), BTreeSet::from([695, 701, 706]));
        assert!(
            asks_report(gui).contains(&"lib plugins::tests: #695, #701, #706".to_string()),
            "{:?}",
            asks_report(gui)
        );
    }

    #[test]
    fn a_whole_target_covers_its_filters_and_other_jobs_run_once() {
        let bf = format!("{BF}[jobs.check]\ncommand = \"\"\"x\"\"\"\n");
        let prs = [
            pr(
                1,
                "next",
                "Tests:\n- test-crate crate=a test=lib filter=x\n- test-crate crate=a test=it filter=y\n- i18n-extract\n- check crate=a\nCoverage: x.\n",
            ),
            pr(
                2,
                "next",
                "Tests:\n- test-crate crate=a test=it\n- i18n-extract\n- check crate=a\n- test-crate crate=b test=lib filter=z\nCoverage: x.\n",
            ),
            pr(
                3,
                "next",
                "Tests:\n- test-crate crate=b\n- test-crate crate=c test=lib+t filter=w\nCoverage: x.\n",
            ),
        ];
        let runs = plan(&prs, &bf).runs("gate/1-2-3");
        let got: Vec<String> = runs.iter().map(args).collect();
        assert_eq!(
            got,
            [
                // `it` asked whole by #2: #1's `y` is in it, `x` stays on lib
                "test-crate crate=a test=it",
                "test-crate crate=a test=lib filter=x",
                "i18n-extract",
                // `check crate=a` is the gate's own check: dropped
                // #3 asked the whole crate: one run, no filter
                "test-crate crate=b",
                "test-crate crate=c test=lib+t filter=w",
            ]
        );
        assert_eq!(runs[2].prs(), BTreeSet::from([1, 2]));
        assert_eq!(runs[3].prs(), BTreeSet::from([2, 3]));
        assert_eq!(runs[0].prs(), BTreeSet::from([1, 2]));
    }

    #[test]
    fn a_red_merged_run_points_at_the_filter_that_failed_or_says_suspect() {
        let runs = plan(&batch_two(), &real_benchfile()).runs("gate/x");
        let gui = &runs[1];
        let log = "    Starting 40 tests across 2 binaries\n        PASS [   0.010s] helios-gui config::tests::a\n        FAIL [   0.012s] (  3/40) helios-gui plugins::tests::every_command_has_an_icon\n        FAIL [   0.500s] helios-gui::it import_camera::shows_the_drawing\n     Summary [   1.0s] 40 tests run: 38 passed, 2 failed\n        FAIL [   0.012s] helios-gui plugins::tests::every_command_has_an_icon\nbench-remote: test-crate (job 1): exit 100\n";
        assert_eq!(
            failed_tests(log),
            [
                (
                    "helios-gui".to_string(),
                    "plugins::tests::every_command_has_an_icon".to_string()
                ),
                (
                    "helios-gui::it".to_string(),
                    "import_camera::shows_the_drawing".to_string()
                ),
            ]
        );
        let (who, why) = culprits(gui, log);
        assert_eq!(who, BTreeSet::from([695, 701, 706]));
        assert!(
            why.contains("import_camera::shows_the_drawing → #701"),
            "{why}"
        );
        assert!(!why.contains("suspect"), "{why}");
        // only #701's filter failed
        let (who, _) = culprits(gui, "FAIL [ 0.1s] helios-gui::it import_camera::x\n");
        assert_eq!(who, BTreeSet::from([701]));
        // a module of the desktop's `it` binary, asked whole
        let (who, _) = culprits(
            &runs[0],
            "FAIL [ 0.1s] helios-gui::it activity_focus::zone\n",
        );
        assert_eq!(who, BTreeSet::from([706]));
        // a build error names no test: every pull request is a suspect
        let (who, why) = culprits(
            gui,
            "error[E0308]: mismatched types\nbench-remote: exit 101\n",
        );
        assert_eq!(who, BTreeSet::from([695, 701, 706]));
        assert!(
            why.contains("suspect") && why.contains("no failing test"),
            "{why}"
        );
        // a failing test no filter selects (a filter's superset): suspects too
        let (who, why) = culprits(gui, "FAIL [ 0.1s] helios-gui::it other::plugins_x\n");
        assert_eq!(who, BTreeSet::from([695, 701, 706]));
        assert!(why.contains("suspect"), "{why}");
    }

    #[test]
    fn a_batch_is_tested_on_a_branch_named_after_its_pull_requests() {
        assert_eq!(temp_branch(&[187, 189]), "gate/187-189");
        assert_eq!(build_ext_job_id("gate/187-189"), "gate-build-187-189");
    }

    #[test]
    fn next_baseline_reads_the_failures_then_the_box_list() {
        let head = "1234567890abcdef1234";
        let req = request_of(&[
            "test-crate".into(),
            "test=it".into(),
            "crate=helios-gui".into(),
            "filter=a+b".into(),
            "branch=gate/train-9".into(),
            "ext_job_id=gate-train-9-r1-1".into(),
        ]);
        assert_eq!(
            req,
            ["test-crate", "crate=helios-gui", "filter=a+b", "test=it"]
        );
        // a recorded failure of that job, checked out at next's head
        let failure = serde_json::json!({
            "id": "20261202-1",
            "job": "test-crate",
            "params": {"crate": "helios-gui", "test": "it", "filter": "a+b", "branch": "gate/7"},
            "errors": ["bench: checkout helios: gate/7 at 1234567890ab", "FAIL [1s] t::x"],
        });
        assert_eq!(
            baseline_from("", std::slice::from_ref(&failure), &req, head),
            Baseline::Red("box job 20261202-1 on next 12345678".into())
        );
        // the same failure on another commit says nothing of next
        assert!(matches!(
            baseline_from("", &[failure], &req, "ffff567890abcdef"),
            Baseline::Unknown(_)
        ));
        // the box's list: a run on next, exact or of the whole suite
        let list = "20261202-3  exit 101   job test-crate crate=helios-gui test=it filter=a+b branch=next  [2 error line(s)]\n";
        assert!(matches!(
            baseline_from(list, &[], &req, head),
            Baseline::Red(w) if w == "box job 20261202-3 on next"
        ));
        let list = "20261202-4  exit 0     job test-crate crate=helios-gui test=it branch=next\n20261202-5  queued     job test-crate crate=helios-gui test=it filter=a+b branch=next\n";
        assert!(matches!(
            baseline_from(list, &[], &req, head),
            Baseline::Green(w) if w.contains("20261202-4")
        ));
        // a red whole suite does not make a filtered run red on next
        let list = "20261202-6  exit 101   job test-crate crate=helios-gui test=it branch=next\n";
        assert!(matches!(
            baseline_from(list, &[], &req, head),
            Baseline::Unknown(_)
        ));
    }

    #[test]
    fn a_gate_branch_box_target_is_named_as_the_box_names_it() {
        // the box turns each `/` of the branch into `_`: `storage rm
        // target/gate/train-123` removed nothing and left 15 GB behind
        let train = train_branch("123");
        assert_eq!(
            crate::remote::storage_key("target", &train),
            "target/gate_train-123"
        );
        assert_eq!(
            crate::remote::storage_key("target", &temp_branch(&[1, 4])),
            "target/gate_1-4"
        );
    }

    #[test]
    fn the_gate_drops_the_check_and_build_it_runs_itself() {
        // #770 listed `check` and `build-gui`: they ran twice
        let bf = format!(
            "{BF}[jobs.check]\ncommand = \"\"\"x\"\"\"\n[jobs.build-gui]\ncommand = \"\"\"x\"\"\"\n"
        );
        let prs = [pr(
            770,
            "next",
            "Tests:\n- check\n- check crate=helios-gui\n- build-gui\n- check src=egui-pop\n- test-crate crate=a test=lib\nCoverage: x.\n",
        )];
        let p = plan(&prs, &bf);
        let got: Vec<String> = p.jobs[0].1.iter().map(crate::guards::line).collect();
        assert_eq!(got, ["check src=egui-pop", "test-crate crate=a test=lib"]);
        assert_eq!(p.notes.len(), 3, "{:?}", p.notes);
        assert!(p.notes[0].contains("`check` dropped"), "{:?}", p.notes);
    }

    #[test]
    fn each_manifest_is_read_against_its_own_branch_s_benchfile() {
        // a pull request that adds a job asks for it in its manifest
        let body = "Tests:\n- new-job\nCoverage: x.\n";
        let prs = [pr(1, "next", body), pr(2, "next", body)];
        let p = plan_with(&prs, |p| {
            if p.number == 1 {
                format!("{BF}[jobs.new-job]\ncommand = \"\"\"x\"\"\"\n")
            } else {
                BF.to_string()
            }
        });
        assert_eq!(p.take, [1]);
        assert_eq!(p.left_out[0].0, 2);
        assert!(p.left_out[0].1.contains("no job `new-job`"));
    }

    #[test]
    fn the_gate_adds_the_registry_guards_a_manifest_misses() {
        let d = |path: &str, line: &str| {
            format!(
                "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,0 +1 @@\n+{line}\n"
            )
        };
        let prs = [
            pr(
                735,
                "next",
                "Tests:\n- test-crate crate=helios-node test=lib filter=folder_scan\nCoverage: x.\n",
            ),
            pr(2, "next", "Tests: none — a constant\n"),
            pr(
                3,
                "next",
                "Tests:\n- test-crate crate=helios-vault\nCoverage: x.\n",
            ),
            pr(4, "next", "Tests: none — docs\n"),
        ];
        let mut p = plan(&prs, &real_benchfile());
        let scan = d(
            "crates/helios-node/src/folder_scan.rs",
            "pub const KNOWN: &str = \"library/scan/known\";",
        );
        add_guards(&mut p, |n| (n != 4).then(|| scan.clone()));
        let lines = |n: u64| -> Vec<String> {
            p.jobs
                .iter()
                .find(|(m, _)| *m == n)
                .map(|(_, j)| j.iter().map(crate::guards::line).collect())
                .unwrap_or_default()
        };
        let scope = "test-crate crate=helios-vault test=lib filter=scope";
        assert_eq!(lines(735)[1], scope);
        assert_eq!(lines(2), [scope]);
        assert_eq!(lines(3), ["test-crate crate=helios-vault"], "covered");
        assert!(lines(4).is_empty());
        assert!(
            p.notes
                .iter()
                .any(|n| n.starts_with("#735: added the registry guard")),
            "{:?}",
            p.notes
        );
        assert!(
            p.notes
                .iter()
                .any(|n| n.contains("#4: registry guards not checked"))
        );
        // the merged runs carry the guard once
        let runs = p.runs("gate/735-2-3-4");
        assert_eq!(
            runs.iter()
                .filter(|r| args(r).contains("helios-vault"))
                .count(),
            1
        );
    }

    fn recheck_job(line: &str) -> manifest::Job {
        let mut words = line.split_whitespace();
        manifest::Job {
            name: words.next().unwrap().into(),
            params: words
                .map(|w| {
                    let (k, v) = w.split_once('=').unwrap();
                    (k.into(), v.into())
                })
                .collect(),
        }
    }

    fn run_of(args: &str) -> Run {
        Run {
            ext_job_id: "x".into(),
            args: args.split_whitespace().map(str::to_string).collect(),
            asks: vec![Ask {
                target: None,
                filter: None,
                prs: BTreeSet::from([1]),
            }],
        }
    }

    #[test]
    fn a_run_whose_filter_matches_no_test_blames_its_manifest_and_is_not_rerun_whole() {
        // the 2026-12-05 red: `filter=settings` on helios-shell, which has
        // no such test; nextest exits 4
        let run = Run {
            ext_job_id: "x".into(),
            args: "test-crate crate=helios-shell filter=settings branch=gate/1 ext_job_id=g-1"
                .split_whitespace()
                .map(str::to_string)
                .collect(),
            asks: vec![Ask {
                target: None,
                filter: Some("settings".into()),
                prs: BTreeSet::from([950]),
            }],
        };
        let log = "    Starting 0 tests across 2 binaries (8 tests skipped)\n\
                   error: no tests to run\n\
                   (hint: use `--no-tests` to customize)\n\
                   bench: job g-1 exit 4\n";
        assert!(no_tests_ran(log));
        assert_eq!(matched_no_test(&run, log), [950]);
        let (who, why) = culprits(&run, log);
        assert_eq!(who, BTreeSet::from([950]));
        assert!(
            why.contains("`test-crate crate=helios-shell filter=settings` matches no test")
                && why.contains("filter=settings (#950)")
                && why.contains("not a flake"),
            "{why}"
        );
        // no rerun of the crate whole: it would pass and hide the red
        assert!(rechecks_of(&run, log).is_empty());
        // a run that ran tests, or a build error, is not one
        let ran = "        FAIL [   0.10s] helios-shell handback::tests::x\n";
        assert!(matched_no_test(&run, ran).is_empty());
        assert!(matched_no_test(&run, "error[E0425]: cannot find value").is_empty());
        let lint = run_of("lint branch=gate/1 ext_job_id=g-2");
        assert!(matched_no_test(&lint, log).is_empty());
    }

    #[test]
    fn a_red_run_rechecks_its_failing_tests_or_its_targets_whole() {
        // the 2026-12-02 red: one failing test of the `it` binary
        let red =
            run_of("test-crate crate=helios-gui test=lib+it branch=gate/train-1 ext_job_id=r1-4");
        let log = "        FAIL [   2.31s] helios-gui::it library_gallery::details_show_the_columns\n\
                   FAIL [   0.10s] helios-gui plugins::tests::x\n";
        let got = rechecks_of(&red, log);
        let lines: Vec<String> = got.iter().map(|r| crate::guards::line(&r.job)).collect();
        assert_eq!(
            lines,
            [
                "test-crate crate=helios-gui test=it filter=library_gallery::details_show_the_columns",
                "test-crate crate=helios-gui test=lib filter=plugins::tests::x",
            ]
        );
        assert!(!got[0].unnamed());
        // no test named (a build error): the run's targets whole
        let filtered = run_of(
            "test-crate crate=helios-gui test=it filter=views branch=gate/train-1 ext_job_id=r1-4",
        );
        let got = rechecks_of(&filtered, "error[E0425]: cannot find value");
        assert_eq!(got.len(), 1);
        assert!(got[0].unnamed());
        assert_eq!(
            crate::guards::line(&got[0].job),
            "test-crate crate=helios-gui test=it"
        );
        // another job as it ran; none for the desktop build the gate runs
        let lint = rechecks_of(&run_of("lint branch=gate/x ext_job_id=y"), "");
        assert_eq!(crate::guards::line(&lint[0].job), "lint");
        assert!(rechecks_of(&run_of("build-gui branch=gate/x"), "").is_empty());
    }

    #[test]
    fn a_narrow_filter_does_not_cover_the_red_test_and_gets_it_added() {
        let test = Recheck {
            job: recheck_job(
                "test-crate crate=helios-gui test=it filter=library_gallery::details_show_the_columns",
            ),
            test: Some((
                "helios-gui::it".into(),
                "library_gallery::details_show_the_columns".into(),
            )),
        };
        // the 2026-12-02 half: its own filters only
        let narrow = run_of(
            "test-crate crate=helios-gui test=it+lib filter=library_commander+library_views+plugins::tests branch=b",
        );
        assert!(!covers(std::slice::from_ref(&narrow), &test));
        // the whole target, a module target, a filter that selects it
        for args in [
            "test-crate crate=helios-gui test=lib+it branch=b",
            "test-crate crate=helios-gui branch=b",
            "test-crate crate=helios-gui test=library_gallery branch=b",
            "test-crate crate=helios-gui test=it filter=library_gallery branch=b",
        ] {
            assert!(covers(&[run_of(args)], &test), "{args}");
        }
        // another crate, another target, another checkout
        for args in [
            "test-crate crate=helios-node test=it branch=b",
            "test-crate crate=helios-gui test=lib branch=b",
            "test-crate crate=helios-gui test=it src=egui-pop branch=b",
        ] {
            assert!(!covers(&[run_of(args)], &test), "{args}");
        }
        // a whole-target recheck: only an unfiltered run of its targets
        let whole = Recheck {
            job: recheck_job("test-crate crate=helios-gui test=it"),
            test: None,
        };
        assert!(covers(
            &[run_of("test-crate crate=helios-gui test=lib+it")],
            &whole
        ));
        assert!(!covers(
            &[run_of("test-crate crate=helios-gui test=it filter=a")],
            &whole
        ));

        // added to the half, asked by each of its pull requests
        let mut jobs = vec![
            (
                827,
                vec![recheck_job(
                    "test-crate crate=helios-gui test=it+lib filter=library_commander+library_views",
                )],
            ),
            (828, Vec::new()),
        ];
        let notes = add_rechecks(&mut jobs, &[test.clone(), whole.clone()], "gate/train-1");
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert!(notes[0].contains(
            "no job of this round ran helios-gui::it library_gallery::details_show_the_columns"
        ));
        assert!(notes[1].contains("its log named no failing test"));
        let borrowed: Vec<(u64, &[manifest::Job])> =
            jobs.iter().map(|(n, j)| (*n, j.as_slice())).collect();
        let runs = merge(&borrowed, "gate/train-1");
        assert!(covers(&runs, &test));
        let red = runs
            .iter()
            .find(|r| covers(std::slice::from_ref(r), &test))
            .unwrap();
        let log = "FAIL [ 1.0s] helios-gui::it library_gallery::details_show_the_columns\n";
        assert_eq!(culprits(red, log).0, BTreeSet::from([827, 828]));
        // covered already: nothing added
        assert!(add_rechecks(&mut jobs, &[test], "gate/train-1").is_empty());
    }
}
