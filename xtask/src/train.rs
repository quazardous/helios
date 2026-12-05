//! The merge train: `cargo xtask gate N M K…` (or `gate --train N,M,K`), a
//! batch gate that bisects on red (docs/next.md, "A merge train").
//!
//! 1. **Preflight** (`gate.rs`, shared with a single gate): each pull
//!    request must have its `pr-lint` green, a valid manifest, its own
//!    `check` green, and GitHub must not call it conflicting with `next`
//!    ([`leave_out_conflicting`]). One that fails is dropped with its
//!    reason; the rest go on.
//! 2. **Train branch:** `gate/train-<stamp>` is `next` with each pull
//!    request merged in order. One that conflicts with those ahead of it is
//!    dropped ([`conflict_reason`]: it needs a rebase) and the train goes on.
//! 3. **One run:** the union of the manifests (`gate::merge`): the same job
//!    with the same parameters runs once, a crate's `test-crate` filters
//!    merge into one run per kind of target, and jobs whose parameters
//!    cannot merge run side by side. A cross-cutting pull request
//!    ([`is_cross_cutting`]) has its filters widened to the whole suites
//!    its manifest names ([`widen_cross_cutting`]).
//! 4. **Green:** `next` fast-forwards to the tested commit, which holds one
//!    `Merge pull request #N` commit per pull request, in order: the
//!    combination the box proved, with no re-run.
//! 5. **Red, next first:** the round is red on a job: what did `next`
//!    itself give on that job ([`Rig::baseline`])? Red on `next` too: the
//!    train stops, "next is red on `<job>`: fix next first", with no pull
//!    request blamed and nothing of the round landed. Green on `next`, or
//!    no result of `next` to compare with (noted): it bisects.
//! 6. **Red:** [`Bisect`]: the train splits in halves, each gated in turn
//!    on the advancing `next`, recursively, until the failing pull requests
//!    are isolated. **Owner first** ([`owner_of`]): when every failing
//!    test of the red round is named and its source file is changed by
//!    exactly one of the round's pull requests (the same one for all), that
//!    pull request is the culprit at once, with no bisect and no rerun of it
//!    alone, and the rest of the round is gated again; `--rerun` turns this
//!    off for the old bisect. Every later round runs the red's failing tests
//!    ([`Recheck`]), added to its jobs when they miss them, so a half whose
//!    narrow filters skip the test is not called green by default. A green half merges as soon as it is proven. A single
//!    pull request red is gated again with the same commits (at most
//!    `--reruns` times, 1 by default): green on a rerun is a flaky failure,
//!    noted and not blamed; red every time is the culprit, reported with
//!    its failing job and tests.
//! 7. The report ([`summary`]) gives each pull request's fate: merged,
//!    dropped with why, culprit with its failing job, or left pending.
//!
//! The planner and the driver are pure: the git, gh and box work is behind
//! [`Rig`], which the tests mock.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::gate::{Plan, Pr};

/// What the gate command was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// `gate N`: one pull request, as the gate always did.
    Single(u64),
    /// `gate N M K…` or `gate --train N,M,K`: a merge train. `rerun`
    /// (`--rerun`): never blame a red by its test's file
    /// ([`owner_of`]), bisect and rerun as before.
    Train {
        prs: Vec<u64>,
        reruns: u32,
        rerun: bool,
    },
}

/// The reruns a single red pull request gets by default before it is
/// blamed.
pub const DEFAULT_RERUNS: u32 = 1;

/// The most reruns `--reruns` accepts: each costs a box round.
pub const MAX_RERUNS: u32 = 3;

/// Reads the gate's arguments: `N`, `N M K…`, `--train N,M,K`, and
/// `--reruns R` and `--rerun` for a train. `None`: a usage error.
pub fn parse_args(args: &[&str]) -> Option<Mode> {
    let mut prs = Vec::new();
    let mut train = false;
    let mut reruns = DEFAULT_RERUNS;
    let mut rerun = false;
    let mut it = args.iter();
    let number = |s: &str| s.trim_start_matches('#').parse::<u64>().ok();
    while let Some(a) = it.next() {
        match *a {
            "--train" => {
                train = true;
                for n in it.next()?.split(',').filter(|s| !s.is_empty()) {
                    prs.push(number(n)?);
                }
            }
            "--reruns" => {
                reruns = it.next()?.parse().ok().filter(|r| *r <= MAX_RERUNS)?;
            }
            "--rerun" => rerun = true,
            a => prs.push(number(a)?),
        }
    }
    let mut seen = Vec::new();
    prs.retain(|n| {
        let fresh = !seen.contains(n);
        seen.push(*n);
        fresh
    });
    match prs.as_slice() {
        [] => None,
        [n] if !train => Some(Mode::Single(*n)),
        _ => Some(Mode::Train { prs, reruns, rerun }),
    }
}

/// Whether a pull request's body declares it cross-cutting: a line that
/// starts with `Cross-cutting` (any case, after a list mark or emphasis),
/// unless it says `Cross-cutting: no`.
pub fn is_cross_cutting(body: &str) -> bool {
    body.lines().any(|l| {
        let l = l
            .trim()
            .trim_start_matches(['-', '*', '>', ' '])
            .to_lowercase();
        let Some(rest) = l.strip_prefix("cross-cutting") else {
            return false;
        };
        let rest = rest.trim_start_matches(['*', ':', ' ']);
        !rest.starts_with("no") || rest.starts_with("not")
    })
}

/// Widens the jobs of each cross-cutting pull request of `plan` to the
/// whole suites its manifest names: a `test-crate` line loses its
/// `filter=`, so the target (or the crate) runs whole. The union then
/// covers every other pull request's filters on those targets
/// (`gate::merge`), so a cross-cutting pull request can ride a train.
pub fn widen_cross_cutting(plan: &mut Plan, prs: &[Pr]) {
    for pr in prs.iter().filter(|p| is_cross_cutting(&p.body)) {
        let Some((_, jobs)) = plan.jobs.iter_mut().find(|(n, _)| *n == pr.number) else {
            continue;
        };
        let mut widened = Vec::new();
        for job in jobs.iter_mut().filter(|j| j.name == "test-crate") {
            if job.params.iter().any(|(k, _)| k == "filter") {
                job.params.retain(|(k, _)| k != "filter");
                widened.push(crate::guards::line(job));
            }
        }
        if !widened.is_empty() {
            plan.notes.push(format!(
                "#{}: cross-cutting, widened to the whole suites: {}",
                pr.number,
                widened.join("; ")
            ));
        }
    }
}

/// Leaves out of `plan` each pull request GitHub says conflicts with its
/// base (`mergeable` is `CONFLICTING`): it needs a rebase before any train.
pub fn leave_out_conflicting(plan: &mut Plan, prs: &[Pr]) {
    for pr in prs {
        if plan.take.contains(&pr.number) && pr.mergeable == "CONFLICTING" {
            plan.leave_out(
                pr.number,
                "GitHub says it conflicts with next: rebase it".into(),
            );
        }
    }
}

/// Why a pull request that did not merge on a train branch is dropped:
/// `ahead` are the pull requests merged before it in that round.
pub fn conflict_reason(ahead: &[u64], err: &str) -> String {
    let first = err.lines().next().unwrap_or("").trim();
    if ahead.is_empty() {
        format!("does not merge into next: rebase it ({first})")
    } else {
        format!(
            "conflicts with {} ahead of it in the train: rebase it onto next once they land ({first})",
            hashes(ahead)
        )
    }
}

fn hashes(prs: &[u64]) -> String {
    prs.iter()
        .map(|n| format!("#{n}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A part of the train waiting to be gated.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Segment {
    prs: Vec<u64>,
    /// Reruns already spent on it (a single pull request red).
    attempt: u32,
    /// Known red without a run: its parent was red and its left sibling
    /// green, so the red is in it (or was flaky: its parts are gated).
    known_red: bool,
    /// The left half of a red segment: green, it tells the right half is
    /// red.
    left_of_red: bool,
}

impl Segment {
    fn new(prs: Vec<u64>) -> Self {
        Segment {
            prs,
            attempt: 0,
            known_red: false,
            left_of_red: false,
        }
    }
}

/// A round the planner asks for: gate these pull requests on `next`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub prs: Vec<u64>,
    /// The same pull request again, with the same commits.
    pub rerun: bool,
}

/// What a round's verdict made of its pull requests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Proven green: they merge now. `flaky`: green on a rerun.
    Green { prs: Vec<u64>, flaky: bool },
    /// Red: split in two halves, gated in turn.
    Split,
    /// A single pull request red: gated again with the same commits.
    Rerun(u64),
    /// Red on every run: the culprit.
    Culprit(u64),
}

/// The bisect planner: which part of the train to gate next, from the
/// verdicts so far. Halves are gated left first; a green half merges at
/// once, so the right half is gated on the advancing `next` (the same
/// combination the red round tested).
#[derive(Debug)]
pub struct Bisect {
    stack: Vec<Segment>,
    current: Option<Segment>,
    max_reruns: u32,
}

impl Bisect {
    pub fn new(train: Vec<u64>, max_reruns: u32) -> Self {
        Bisect {
            stack: vec![Segment::new(train)],
            current: None,
            max_reruns,
        }
    }

    /// The next round to gate, or `None` when the train is done.
    pub fn next_step(&mut self) -> Option<Step> {
        assert!(self.current.is_none(), "a round is still open");
        while let Some(seg) = self.stack.pop() {
            if seg.prs.is_empty() {
                continue;
            }
            if seg.known_red && seg.prs.len() > 1 {
                self.split(seg);
                continue;
            }
            let step = Step {
                prs: seg.prs.clone(),
                rerun: seg.attempt > 0,
            };
            self.current = Some(seg);
            return Some(step);
        }
        None
    }

    fn split(&mut self, seg: Segment) {
        let mid = seg.prs.len().div_ceil(2);
        let (left, right) = seg.prs.split_at(mid);
        self.stack.push(Segment::new(right.to_vec()));
        self.stack.push(Segment {
            left_of_red: true,
            ..Segment::new(left.to_vec())
        });
    }

    /// The verdict of the round [`Bisect::next_step`] gave.
    pub fn record(&mut self, green: bool) -> Event {
        let seg = self.current.take().expect("no round open");
        if green {
            if seg.left_of_red
                && let Some(right) = self.stack.last_mut()
            {
                right.known_red = true;
            }
            return Event::Green {
                flaky: seg.attempt > 0,
                prs: seg.prs,
            };
        }
        if seg.prs.len() > 1 {
            self.split(seg);
            return Event::Split;
        }
        let n = seg.prs[0];
        if seg.attempt < self.max_reruns {
            self.stack.push(Segment {
                attempt: seg.attempt + 1,
                ..seg
            });
            Event::Rerun(n)
        } else {
            Event::Culprit(n)
        }
    }

    /// The open round was red and its failing tests point at `n` alone
    /// ([`owner_of`]): `n` is the culprit without a rerun, and the rest of
    /// the round is gated again as one part.
    pub fn blame(&mut self, n: u64) -> Event {
        self.blame_all(&[n]);
        Event::Culprit(n)
    }

    /// The open round was red and `culprits` are known without a rerun
    /// (a filter of theirs matched no test): the rest of the round is gated
    /// again as one part.
    pub fn blame_all(&mut self, culprits: &[u64]) {
        let seg = self.current.take().expect("no round open");
        let rest: Vec<u64> = seg
            .prs
            .into_iter()
            .filter(|m| !culprits.contains(m))
            .collect();
        if !rest.is_empty() {
            self.stack.push(Segment::new(rest));
        }
    }

    /// Takes `n` out of the train (it did not merge on the branch).
    pub fn drop_pr(&mut self, n: u64) {
        for seg in self.stack.iter_mut().chain(self.current.as_mut()) {
            seg.prs.retain(|m| *m != n);
        }
    }

    /// Closes the open round without a verdict (nothing of it merged).
    pub fn skip(&mut self) {
        self.current = None;
    }

    /// Every pull request not decided yet, in train order.
    pub fn remaining(&self) -> Vec<u64> {
        let mut v: Vec<u64> = self.current.iter().flat_map(|s| s.prs.clone()).collect();
        for seg in self.stack.iter().rev() {
            for n in &seg.prs {
                if !v.contains(n) {
                    v.push(*n);
                }
            }
        }
        v
    }
}

/// What a red run failed, for every later round of the train to run
/// again: a half whose own jobs skip the failing test would be green
/// without having run it, and the red called flaky (a deterministic red of
/// a narrowly filtered pull request merged so on 2026-12-02).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recheck {
    /// The job that runs it: `test-crate` on the test's crate and target
    /// with its name as the filter; the run's targets whole when its log
    /// names no failing test; any other job as it ran.
    pub job: crate::manifest::Job,
    /// The failing test the job must select, `(binary id, name)` as
    /// nextest names it; `None`: the job runs whole.
    pub test: Option<(String, String)>,
}

impl Recheck {
    /// Whether the failing test's name could not be read from the red
    /// log, so its whole target runs instead.
    pub fn unnamed(&self) -> bool {
        self.job.name == "test-crate" && self.test.is_none()
    }
}

/// A red box run of a round: the job and what its log blames.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedRun {
    /// The job as it ran, with its box id.
    pub job: String,
    /// The job and its parameters, without `branch=` and the box id: what
    /// `next`'s own result on that job is looked up by.
    pub request: Vec<String>,
    /// The failing tests and who they point at, or why every pull request
    /// of the run is a suspect (`gate::culprits`).
    pub why: String,
    /// What every later round runs again (`gate::rechecks_of`).
    pub rechecks: Vec<Recheck>,
    /// The failing tests its log names; empty when it names none (a build
    /// error, a timeout, a job other than `test-crate`): then the red
    /// cannot be blamed by file ([`owner_of`]).
    pub tests: Vec<FailedTest>,
    /// The pull requests whose filters made this `test-crate` run select
    /// no test (`gate::matched_no_test`): culprits at once, never rerun
    /// whole and called flaky.
    pub matched_no_test: Vec<u64>,
}

/// A failing test a red log names, as nextest does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailedTest {
    /// The crate the `test-crate` job ran (`helios-gui`).
    pub krate: String,
    /// The nextest binary id: `helios-gui` (the library), `helios-gui::it`
    /// (a test target).
    pub binary: String,
    /// The test's path in its binary: `import::tests::x`.
    pub name: String,
}

/// The source file of the failing test `t`, its crate in `dir` (from the
/// repository root): the deepest module file of its path that `exists`,
/// down to the target's root (`src/lib.rs`, `tests/<t>.rs` or
/// `tests/<t>/main.rs`). `None`: no such file (a binary target, a crate
/// laid out otherwise).
pub fn test_source(dir: &str, t: &FailedTest, exists: impl Fn(&str) -> bool) -> Option<String> {
    let dir = dir.trim_end_matches('/');
    // (the target's root file, the folder its `mod` files live in)
    let roots: Vec<(String, String)> = if t.binary == t.krate {
        vec![(format!("{dir}/src/lib.rs"), format!("{dir}/src"))]
    } else {
        let target = t.binary.strip_prefix(&t.krate)?.strip_prefix("::")?;
        if target.contains('/') {
            return None;
        }
        vec![
            (
                format!("{dir}/tests/{target}/main.rs"),
                format!("{dir}/tests/{target}"),
            ),
            (format!("{dir}/tests/{target}.rs"), format!("{dir}/tests")),
        ]
    };
    let (root, base) = roots.into_iter().find(|(r, _)| exists(r))?;
    // the modules of its path: all but the test function itself
    let segments: Vec<&str> = t.name.split("::").collect();
    let modules = &segments[..segments.len().saturating_sub(1)];
    for depth in (1..=modules.len()).rev() {
        let path = modules[..depth].join("/");
        for file in [format!("{base}/{path}.rs"), format!("{base}/{path}/mod.rs")] {
            if exists(&file) {
                return Some(file);
            }
        }
    }
    Some(root)
}

/// The one pull request that changes every file of `sources` (the failing
/// tests' source files), from each pull request's `changed` files. `None`
/// when a source is unknown, changed by none or by several, or when the
/// sources point at different pull requests: the red is then bisected.
pub fn sole_owner(sources: &[Option<String>], changed: &[(u64, Vec<String>)]) -> Option<u64> {
    if sources.is_empty() {
        return None;
    }
    let mut owner = None;
    for source in sources {
        let source = source.as_ref()?;
        let who: Vec<u64> = changed
            .iter()
            .filter(|(_, files)| files.contains(source))
            .map(|(n, _)| *n)
            .collect();
        let [n] = who.as_slice() else {
            return None;
        };
        if owner.is_some_and(|o| o != *n) {
            return None;
        }
        owner = Some(*n);
    }
    owner
}

/// Who the red `round` points at by file: [`sole_owner`] of its failing
/// tests' sources among its merged pull requests, with the line the log
/// gets. `None` when a red run names no failing test (the desktop build,
/// a build error, a lint).
fn owner_of(rig: &mut impl Rig, round: &Round) -> Option<(u64, String)> {
    if round.red.iter().any(|r| r.tests.is_empty()) {
        return None;
    }
    let tests: Vec<&FailedTest> = round.red.iter().flat_map(|r| &r.tests).collect();
    let sources: Vec<Option<String>> = tests
        .iter()
        .map(|t| rig.test_source(&round.tested, t))
        .collect();
    let changed: Vec<(u64, Vec<String>)> = round
        .merged
        .iter()
        .map(|n| (*n, rig.changed_files(*n)))
        .collect();
    let n = sole_owner(&sources, &changed)?;
    let mut files: Vec<String> = Vec::new();
    for f in sources.into_iter().flatten() {
        if !files.contains(&f) {
            files.push(f);
        }
    }
    Some((
        n,
        format!(
            "    the failing tests are in {}, which only #{n} changes: #{n} is the culprit, no rerun of it alone (--rerun bisects)",
            files.join(", ")
        ),
    ))
}

/// What one round on the box gave.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Round {
    /// The pull requests merged on the branch, in order.
    pub merged: Vec<u64>,
    /// Those that did not merge, with git's error.
    pub conflicts: Vec<(u64, String)>,
    /// The tested commit.
    pub tested: String,
    /// The red runs (the desktop build included); empty is green.
    pub red: Vec<RedRun>,
    /// The round's report lines (each run, who asked what).
    pub report: String,
    /// The round could not run (a push, a box refusal): the train stops.
    pub error: Option<String>,
}

/// What `next` itself gave on a job a round was red on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Baseline {
    /// Red on `next` too: which run says so.
    Red(String),
    /// Green on `next`: which run says so.
    Green(String),
    /// No result of `next` on that job: why.
    Unknown(String),
}

/// The git, gh and box work of a train, so the driver is testable.
pub trait Rig {
    /// Builds the train branch from the current `next` with `prs` merged in
    /// order, runs the union of their manifests on the box, and says how it
    /// went. Called again with the same pull requests and an unmoved `next`,
    /// it tests the same commits. Each of `rechecks` the union misses is
    /// added to the run (`gate::add_rechecks`), and the report says so.
    fn round(&mut self, label: &str, prs: &[u64], rechecks: &[Recheck]) -> Round;
    /// Fast-forwards `next` to the round's tested commit; the new head, or
    /// why not (`next` moved meanwhile).
    fn land(&mut self, round: &Round) -> Result<String, String>;
    /// `next`'s own last result on the job of `run` (a red run of a round).
    fn baseline(&mut self, run: &RedRun) -> Baseline;
    /// Removes the train branch and its box storage.
    fn clean(&mut self);
    /// The files pull request `n` changes against `next`, from the
    /// repository root; empty when unknown.
    fn changed_files(&mut self, n: u64) -> Vec<String>;
    /// The source file of the failing test `t` in the commit `tested`
    /// ([`test_source`]).
    fn test_source(&mut self, tested: &str, t: &FailedTest) -> Option<String>;
}

/// What became of one pull request of the train.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fate {
    /// In `next` at `head`; `flaky` when a red did not reproduce.
    Merged { head: String, flaky: bool },
    /// Out of the train before any verdict, with why.
    Dropped(String),
    /// Red on every run, alone on `next`.
    Culprit(Vec<RedRun>),
    /// Not decided: the train stopped.
    Pending(String),
}

/// The train's outcome: each pull request's fate, and the rounds.
#[derive(Debug, Default)]
pub struct Outcome {
    pub fates: BTreeMap<u64, Fate>,
    /// One line per round and its verdict, then the notes (flaky reds).
    pub log: Vec<String>,
    /// The tested commit of the last green round (for its desktop build).
    pub last_green: Option<String>,
    /// The train stopped because `next` itself is red: why.
    pub next_red: Option<String>,
}

/// The first red run of `red` that is red on `next` too, with where it
/// says so; `None` when none is, and then a note for each red run with no
/// result of `next` to compare with. Each job is looked up once per train
/// (`seen`).
fn red_on_next(
    rig: &mut impl Rig,
    red: &[RedRun],
    seen: &mut BTreeMap<Vec<String>, Baseline>,
    log: &mut Vec<String>,
) -> Option<(String, String)> {
    for run in red {
        let fresh = !seen.contains_key(&run.request);
        let baseline = seen
            .entry(run.request.clone())
            .or_insert_with(|| rig.baseline(run))
            .clone();
        let job = if run.request.is_empty() {
            run.job.clone()
        } else {
            run.request.join(" ")
        };
        match baseline {
            Baseline::Red(at) => return Some((job, at)),
            Baseline::Green(at) if fresh => {
                log.push(format!("    {job} is green on next ({at}): bisecting"));
            }
            Baseline::Unknown(why) if fresh => {
                log.push(format!(
                    "    no result of next on {job} to compare with ({why}): bisecting"
                ));
            }
            Baseline::Green(_) | Baseline::Unknown(_) => {}
        }
    }
    None
}

/// Adds the rechecks of `red` not in `rechecks` yet, with a log line each.
fn add_rechecks(rechecks: &mut Vec<Recheck>, red: &[RedRun], log: &mut Vec<String>) {
    for run in red {
        for r in &run.rechecks {
            if rechecks.contains(r) {
                continue;
            }
            let line = crate::guards::line(&r.job);
            log.push(match &r.test {
                Some((binary, name)) => {
                    format!("    every later round runs {binary} {name} (`{line}`)")
                }
                None if r.unnamed() => format!(
                    "    the log of {} names no failing test: every later round runs `{line}` whole",
                    run.job
                ),
                None => format!("    every later round runs `{line}`"),
            });
            rechecks.push(r.clone());
        }
    }
}

/// Runs the train `train` (preflight done) on `rig`, bisecting on red;
/// with `by_file`, a red whose failing tests are in one pull request's
/// files blames it at once ([`owner_of`]). Round labels are `r1`, `r2`…
/// for the box ids.
pub fn drive(rig: &mut impl Rig, train: &[u64], max_reruns: u32, by_file: bool) -> Outcome {
    let mut out = Outcome::default();
    let mut bisect = Bisect::new(train.to_vec(), max_reruns);
    // the multi-PR rounds that were red, to tell a red that did not
    // reproduce in any of its parts
    let mut reds: Vec<Vec<u64>> = Vec::new();
    let mut baselines = BTreeMap::new();
    // the failing tests of every red so far: each later round runs them
    let mut rechecks: Vec<Recheck> = Vec::new();
    let mut k = 0;
    while let Some(step) = bisect.next_step() {
        k += 1;
        let label = format!("r{k}");
        let round = rig.round(&label, &step.prs, &rechecks);
        for (n, err) in &round.conflicts {
            let ahead: Vec<u64> = step
                .prs
                .iter()
                .take_while(|m| *m != n)
                .filter(|m| round.merged.contains(m))
                .copied()
                .collect();
            bisect.drop_pr(*n);
            out.fates
                .insert(*n, Fate::Dropped(conflict_reason(&ahead, err)));
        }
        if let Some(e) = &round.error {
            bisect.skip();
            out.log
                .push(format!("{label} {}: could not run: {e}", hashes(&step.prs)));
            for n in bisect.remaining().into_iter().chain(round.merged.clone()) {
                out.fates
                    .entry(n)
                    .or_insert_with(|| Fate::Pending(format!("the train stopped: {e}")));
            }
            break;
        }
        if round.merged.is_empty() {
            bisect.skip();
            continue;
        }
        let green = round.red.is_empty();
        let what = if step.rerun { " (rerun)" } else { "" };
        out.log.push(format!(
            "{label} {}{what}: {}",
            hashes(&round.merged),
            if green { "green" } else { "RED" }
        ));
        for line in round.report.lines() {
            out.log.push(format!("    {line}"));
        }
        // a filter that matched no test: its pull requests are the
        // culprits, with no rerun (a rerun of the target whole would pass
        // and call the dead filter a flake)
        let empty: Vec<u64> = round
            .red
            .iter()
            .flat_map(|r| r.matched_no_test.iter().copied())
            .filter(|n| round.merged.contains(n))
            .fold(Vec::new(), |mut v, n| {
                if !v.contains(&n) {
                    v.push(n);
                }
                v
            });
        if !empty.is_empty() {
            for run in round.red.iter().filter(|r| !r.matched_no_test.is_empty()) {
                out.log.push(format!("    {}: {}", run.job, run.why));
            }
            bisect.blame_all(&empty);
            for n in empty {
                let runs: Vec<RedRun> = round
                    .red
                    .iter()
                    .filter(|r| r.matched_no_test.contains(&n))
                    .cloned()
                    .collect();
                out.fates.insert(n, Fate::Culprit(runs));
            }
            continue;
        }
        if !green
            && let Some((job, at)) = red_on_next(rig, &round.red, &mut baselines, &mut out.log)
        {
            // Not the train's fault: blaming one of its pull requests, or
            // merging none, would hide that next itself is broken.
            bisect.skip();
            let why = format!("next is red on {job}: fix next first");
            out.log
                .push(format!("    {why} ({at}); no pull request blamed"));
            out.next_red = Some(why.clone());
            for n in bisect.remaining().into_iter().chain(round.merged.clone()) {
                out.fates
                    .entry(n)
                    .or_insert_with(|| Fate::Pending(why.clone()));
            }
            break;
        }
        let mut head = None;
        if green {
            match rig.land(&round) {
                Ok(h) => head = Some(h),
                Err(e) => {
                    bisect.skip();
                    out.log.push(format!("    green, but not landed: {e}"));
                    for n in bisect.remaining().into_iter().chain(round.merged.clone()) {
                        out.fates.entry(n).or_insert_with(|| {
                            Fate::Pending(format!("green but not landed ({e}): gate it again"))
                        });
                    }
                    break;
                }
            }
            out.last_green = Some(round.tested.clone());
        }
        if !green
            && by_file
            && let Some((n, line)) = owner_of(rig, &round)
        {
            out.log.push(line);
            if let Event::Culprit(n) = bisect.blame(n) {
                out.fates.insert(n, Fate::Culprit(round.red.clone()));
            }
            add_rechecks(&mut rechecks, &round.red, &mut out.log);
            continue;
        }
        match bisect.record(green) {
            Event::Green { prs, flaky } => {
                let head = head.unwrap_or_default();
                for n in prs {
                    out.fates.insert(
                        n,
                        Fate::Merged {
                            head: head.clone(),
                            flaky,
                        },
                    );
                }
            }
            Event::Split => reds.push(round.merged.clone()),
            Event::Rerun(_) => {}
            Event::Culprit(n) => {
                out.fates.insert(n, Fate::Culprit(round.red.clone()));
            }
        }
        if !green {
            add_rechecks(&mut rechecks, &round.red, &mut out.log);
        }
    }
    for red in reds {
        let blamed = red
            .iter()
            .any(|n| matches!(out.fates.get(n), Some(Fate::Culprit(_)) | None));
        if !blamed {
            out.log.push(format!(
                "note: the red of {} did not reproduce in its parts: flaky, nobody blamed",
                hashes(&red)
            ));
        }
    }
    rig.clean();
    out
}

/// The train's report for the tester's handover: one line per pull
/// request in train order (with the preflight's drops), then the rounds.
pub fn summary(train: &[u64], dropped: &[(u64, String)], out: &Outcome) -> String {
    let mut s = String::from("merge train:\n");
    if let Some(why) = &out.next_red {
        let _ = writeln!(s, "  STOPPED: {why}");
    }
    let mut order: Vec<u64> = train.to_vec();
    for (n, _) in dropped {
        if !order.contains(n) {
            order.push(*n);
        }
    }
    for n in order {
        let line = if let Some((_, why)) = dropped.iter().find(|(m, _)| *m == n) {
            format!("dropped: {why}")
        } else {
            match out.fates.get(&n) {
                Some(Fate::Merged { head, flaky }) => {
                    let short = &head[..head.len().min(8)];
                    if *flaky {
                        format!(
                            "merged (next {short}); its red did not reproduce on a rerun: flaky, not blamed"
                        )
                    } else {
                        format!("merged (next {short})")
                    }
                }
                Some(Fate::Dropped(why)) => format!("dropped: {why}"),
                Some(Fate::Culprit(runs)) => {
                    let mut l = String::from("CULPRIT, red alone on next");
                    for r in runs {
                        let _ = write!(l, "\n      {}: {}", r.job, r.why);
                    }
                    l
                }
                Some(Fate::Pending(why)) => format!("pending: {why}"),
                None => "pending: not reached".into(),
            }
        };
        let _ = writeln!(s, "  #{n}: {line}");
    }
    if !out.log.is_empty() {
        s.push_str("rounds:\n");
        for l in &out.log {
            let _ = writeln!(s, "  {l}");
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plays the planner against `bad` (red whenever one is in the round),
    /// `flaky` (red on its first run only): the rounds gated, in order.
    fn play(train: &[u64], bad: &[u64], flaky: &[u64], reruns: u32) -> (Vec<Step>, Vec<Event>) {
        let mut b = Bisect::new(train.to_vec(), reruns);
        let mut steps = Vec::new();
        let mut events = Vec::new();
        let mut seen_flaky = Vec::new();
        while let Some(step) = b.next_step() {
            let mut red = step.prs.iter().any(|n| bad.contains(n));
            for n in &step.prs {
                if flaky.contains(n) && !seen_flaky.contains(n) {
                    seen_flaky.push(*n);
                    red = true;
                }
            }
            steps.push(step);
            events.push(b.record(!red));
        }
        (steps, events)
    }

    fn gated(steps: &[Step]) -> Vec<(Vec<u64>, bool)> {
        steps.iter().map(|s| (s.prs.clone(), s.rerun)).collect()
    }

    #[test]
    fn an_all_green_train_is_one_round() {
        let (steps, events) = play(&[1, 2, 3, 4], &[], &[], 1);
        assert_eq!(gated(&steps), [(vec![1, 2, 3, 4], false)]);
        assert_eq!(
            events,
            [Event::Green {
                prs: vec![1, 2, 3, 4],
                flaky: false
            }]
        );
    }

    #[test]
    fn one_bad_pull_request_in_four_is_isolated_by_halves() {
        let (steps, events) = play(&[1, 2, 3, 4], &[3], &[], 1);
        assert_eq!(
            gated(&steps),
            [
                (vec![1, 2, 3, 4], false),
                // the left half green merges; the right is then known red
                // and split without a run of its own
                (vec![1, 2], false),
                (vec![3], false),
                (vec![3], true),
                (vec![4], false),
            ]
        );
        assert_eq!(
            events,
            [
                Event::Split,
                Event::Green {
                    prs: vec![1, 2],
                    flaky: false
                },
                Event::Rerun(3),
                Event::Culprit(3),
                Event::Green {
                    prs: vec![4],
                    flaky: false
                },
            ]
        );
    }

    #[test]
    fn two_bad_pull_requests_are_both_isolated() {
        let (steps, events) = play(&[1, 2, 3, 4], &[2, 3], &[], 1);
        assert_eq!(
            gated(&steps),
            [
                (vec![1, 2, 3, 4], false),
                (vec![1, 2], false),
                (vec![1], false),
                (vec![2], false),
                (vec![2], true),
                // the left half was red: the right is gated whole
                (vec![3, 4], false),
                (vec![3], false),
                (vec![3], true),
                (vec![4], false),
            ]
        );
        let culprits: Vec<u64> = events
            .iter()
            .filter_map(|e| match e {
                Event::Culprit(n) => Some(*n),
                _ => None,
            })
            .collect();
        assert_eq!(culprits, [2, 3]);
    }

    #[test]
    fn a_red_that_passes_on_rerun_is_flaky_and_not_blamed() {
        // #2 fails once, alone and in the train
        let (steps, events) = play(&[1, 2], &[], &[2], 1);
        assert_eq!(
            gated(&steps),
            [(vec![1, 2], false), (vec![1], false), (vec![2], false)]
        );
        assert!(!events.iter().any(|e| matches!(e, Event::Culprit(_))));
        // without reruns, a red alone is blamed at once
        let (_, events) = play(&[1], &[1], &[], 0);
        assert_eq!(events, [Event::Culprit(1)]);
        // reruns are bounded: red three times with two reruns
        let (steps, events) = play(&[7], &[7], &[], 2);
        assert_eq!(steps.len(), 3);
        assert_eq!(events.last(), Some(&Event::Culprit(7)));
    }

    #[test]
    fn an_odd_train_puts_the_extra_pull_request_left() {
        let (steps, _) = play(&[1, 2, 3], &[1], &[], 0);
        assert_eq!(
            gated(&steps),
            [
                (vec![1, 2, 3], false),
                (vec![1, 2], false),
                (vec![1], false),
                (vec![2], false),
                (vec![3], false),
            ]
        );
    }

    #[test]
    fn the_arguments_pick_a_single_gate_or_a_train() {
        assert_eq!(parse_args(&["812"]), Some(Mode::Single(812)));
        assert_eq!(parse_args(&["#812"]), Some(Mode::Single(812)));
        let train = |prs: &[u64], reruns| {
            Some(Mode::Train {
                prs: prs.to_vec(),
                reruns,
                rerun: false,
            })
        };
        assert_eq!(parse_args(&["1", "2", "3"]), train(&[1, 2, 3], 1));
        assert_eq!(parse_args(&["--train", "1,2,3"]), train(&[1, 2, 3], 1));
        assert_eq!(parse_args(&["--train", "5"]), train(&[5], 1));
        assert_eq!(
            parse_args(&["--train", "1,2", "--reruns", "2"]),
            train(&[1, 2], 2)
        );
        assert_eq!(parse_args(&["1", "1", "2"]), train(&[1, 2], 1));
        assert_eq!(parse_args(&[]), None);
        assert_eq!(parse_args(&["x"]), None);
        assert_eq!(parse_args(&["--train"]), None);
        assert_eq!(parse_args(&["1", "2", "--reruns", "9"]), None);
        assert_eq!(
            parse_args(&["1", "2", "--rerun"]),
            Some(Mode::Train {
                prs: vec![1, 2],
                reruns: 1,
                rerun: true,
            })
        );
    }

    #[test]
    fn a_cross_cutting_body_is_recognised() {
        assert!(is_cross_cutting("Cross-cutting: the undo stack\n"));
        assert!(is_cross_cutting("text\n- **Cross-cutting**: the bus\n"));
        assert!(is_cross_cutting("cross-cutting\n"));
        assert!(!is_cross_cutting("Cross-cutting: no\n"));
        assert!(!is_cross_cutting("This is not cross-cutting.\n"));
        assert!(!is_cross_cutting("Tests:\n- test-crate crate=a\n"));
    }

    fn pr(number: u64, body: &str, mergeable: &str) -> Pr {
        Pr {
            number,
            branch: format!("feat/{number}"),
            base: "next".into(),
            title: format!("Change {number}"),
            body: body.into(),
            mergeable: mergeable.into(),
        }
    }

    const BF: &str = "[jobs.test-crate]\ncommand = \"\"\"cargo test -p ${crate} ${test:+--test $test} ${filter:-} ${branch}\"\"\"\n[jobs.lint]\ncommand = \"\"\"x\"\"\"\n";

    fn args(run: &crate::gate::Run) -> String {
        run.args
            .iter()
            .filter(|a| !a.starts_with("branch=") && !a.starts_with("ext_job_id="))
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn the_union_dedups_merges_filters_and_widens_a_cross_cutting_pull_request() {
        let prs = [
            pr(
                1,
                "Tests:\n- test-crate crate=gui test=lib filter=a\n- test-crate crate=gui test=it filter=x\n- lint\nCoverage: c.\n",
                "MERGEABLE",
            ),
            pr(
                2,
                "Tests:\n- test-crate crate=gui test=lib filter=b+a\n- lint\n- test-crate crate=node test=lib filter=n\nCoverage: c.\n",
                "MERGEABLE",
            ),
            pr(
                3,
                "Cross-cutting: the value store.\n\nTests:\n- test-crate crate=gui test=it filter=y\nCoverage: c.\n",
                "UNKNOWN",
            ),
        ];
        let mut plan = crate::gate::plan(&prs, BF);
        // without the cross-cutting rule: filters merge, `lint` once
        let runs = plan.runs("gate/train-x");
        let got: Vec<String> = runs.iter().map(args).collect();
        assert_eq!(
            got,
            [
                "test-crate crate=gui test=lib+it filter=a+b+x+y",
                "lint",
                "test-crate crate=node test=lib filter=n",
            ]
        );
        widen_cross_cutting(&mut plan, &prs);
        assert!(
            plan.notes
                .iter()
                .any(|n| n.starts_with("#3: cross-cutting, widened")),
            "{:?}",
            plan.notes
        );
        let runs = plan.runs("gate/train-x");
        let got: Vec<String> = runs.iter().map(args).collect();
        // #3 widened `it` whole: #1's `x` rides in it; `lib` stays filtered
        assert_eq!(
            got,
            [
                "test-crate crate=gui test=it",
                "test-crate crate=gui test=lib filter=a+b",
                "lint",
                "test-crate crate=node test=lib filter=n",
            ]
        );
        assert_eq!(
            runs[0].prs(),
            std::collections::BTreeSet::from([1, 3]),
            "#1's filter is covered and still points at it"
        );
    }

    #[test]
    fn the_preflight_drops_a_conflicting_or_invalid_pull_request() {
        let ok = "Tests:\n- lint\nCoverage: c.\n";
        let prs = [
            pr(1, ok, "MERGEABLE"),
            pr(2, ok, "CONFLICTING"),
            pr(3, "no manifest", "MERGEABLE"),
            pr(4, ok, "UNKNOWN"),
            pr(5, ok, "MERGEABLE"),
        ];
        let mut plan = crate::gate::plan(&prs, BF);
        leave_out_conflicting(&mut plan, &prs);
        crate::gate::leave_out_red_pr_lint(&mut plan, |n| {
            Ok(format!(
                r#"[{{"name":"linters","state":"X","workflow":"pr-lint","bucket":"{}"}}]"#,
                if n == 5 { "fail" } else { "pass" }
            ))
        });
        assert_eq!(plan.take, [1, 4]);
        let why = |n: u64| {
            plan.left_out
                .iter()
                .find(|(m, _)| *m == n)
                .map(|(_, w)| w.clone())
                .unwrap()
        };
        assert!(why(2).contains("conflicts with next"), "{}", why(2));
        assert!(why(3).contains("manifest"), "{}", why(3));
        assert!(why(5).contains("`linters`"), "{}", why(5));
    }

    /// A mock box: a pull request in `bad` turns a round red, one in
    /// `flaky` on its first run only, one in `conflicts` does not merge
    /// after the pull requests it names.
    #[derive(Default)]
    struct MockRig {
        bad: Vec<u64>,
        flaky: Vec<u64>,
        conflicts: Vec<(u64, u64)>,
        next: Vec<u64>,
        rounds: Vec<Vec<u64>>,
        landed: Vec<Vec<u64>>,
        refuse_land: bool,
        cleaned: bool,
        /// What `baseline` answers; `None`: green on next.
        next_baseline: Option<Baseline>,
        baselines_asked: usize,
        /// Each pull request's changed files; a red of `n` fails the test
        /// `t{n}::broken`, whose source is `src/t{n}.rs`.
        files: Vec<(u64, Vec<String>)>,
        /// Pull requests whose filter matches no test: their run selects
        /// none, on every attempt.
        empty: Vec<u64>,
    }

    impl Rig for MockRig {
        fn round(&mut self, label: &str, prs: &[u64], _rechecks: &[Recheck]) -> Round {
            let mut merged = Vec::new();
            let mut conflicts = Vec::new();
            for n in prs {
                let clash = self
                    .conflicts
                    .iter()
                    .any(|(a, b)| a == n && (merged.contains(b) || self.next.contains(b)));
                if clash {
                    conflicts.push((*n, "CONFLICT (content): Merge conflict in a.rs".into()));
                } else {
                    merged.push(*n);
                }
            }
            self.rounds.push(merged.clone());
            let mut red = Vec::new();
            for n in merged.iter().filter(|n| self.empty.contains(n)) {
                red.push(RedRun {
                    job: format!("test-crate crate=shell filter=settings ({label})"),
                    request: vec![
                        "test-crate".into(),
                        "crate=shell".into(),
                        "filter=settings".into(),
                    ],
                    why: format!("no tests to run: matches no test (filter=settings (#{n}))"),
                    rechecks: Vec::new(),
                    tests: Vec::new(),
                    matched_no_test: vec![*n],
                });
            }
            for n in &merged {
                let once = self.flaky.contains(n);
                if self.bad.contains(n) || once {
                    if once {
                        self.flaky.retain(|m| m != n);
                    }
                    red.push(RedRun {
                        job: format!("test-crate crate=gui ({label})"),
                        request: vec!["test-crate".into(), "crate=gui".into()],
                        why: format!("helios-gui t::broken → #{n}"),
                        rechecks: Vec::new(),
                        tests: vec![FailedTest {
                            krate: "gui".into(),
                            binary: "gui".into(),
                            name: format!("t{n}::broken"),
                        }],
                        matched_no_test: Vec::new(),
                    });
                }
            }
            Round {
                tested: format!("{label}0000000000"),
                merged,
                conflicts,
                red,
                report: String::new(),
                error: None,
            }
        }

        fn land(&mut self, round: &Round) -> Result<String, String> {
            if self.refuse_land {
                return Err("next moved".into());
            }
            self.next.extend(&round.merged);
            self.landed.push(round.merged.clone());
            Ok(round.tested.clone())
        }

        fn baseline(&mut self, _run: &RedRun) -> Baseline {
            self.baselines_asked += 1;
            self.next_baseline
                .clone()
                .unwrap_or_else(|| Baseline::Green("job n1".into()))
        }

        fn clean(&mut self) {
            self.cleaned = true;
        }

        fn changed_files(&mut self, n: u64) -> Vec<String> {
            self.files
                .iter()
                .find(|(m, _)| *m == n)
                .map(|(_, f)| f.clone())
                .unwrap_or_default()
        }

        fn test_source(&mut self, _tested: &str, t: &FailedTest) -> Option<String> {
            let module = t.name.split("::").next()?;
            Some(format!("src/{module}.rs"))
        }
    }

    #[test]
    fn the_driver_merges_green_halves_and_reports_the_culprit() {
        let mut rig = MockRig {
            bad: vec![3],
            ..MockRig::default()
        };
        let out = drive(&mut rig, &[1, 2, 3, 4], 1, true);
        assert_eq!(rig.landed, [vec![1, 2], vec![4]]);
        assert_eq!(rig.next, [1, 2, 4]);
        assert!(rig.cleaned);
        assert!(matches!(out.fates[&1], Fate::Merged { flaky: false, .. }));
        let Fate::Culprit(runs) = &out.fates[&3] else {
            panic!("{:?}", out.fates)
        };
        assert!(runs[0].why.contains("t::broken → #3"));
        let s = summary(&[1, 2, 3, 4], &[(9, "`pr-lint` red".into())], &out);
        assert!(s.contains("#1: merged (next r2000000)"), "{s}");
        assert!(s.contains("#3: CULPRIT"), "{s}");
        assert!(s.contains("t::broken"), "{s}");
        assert!(s.contains("#9: dropped: `pr-lint` red"), "{s}");
        assert!(s.contains("r4 #3 (rerun): RED"), "{s}");
    }

    #[test]
    fn the_driver_drops_a_conflicting_pull_request_and_goes_on() {
        // #3 conflicts with #2 once #2 is ahead of it
        let mut rig = MockRig {
            conflicts: vec![(3, 2)],
            ..MockRig::default()
        };
        let out = drive(&mut rig, &[1, 2, 3, 4], 1, true);
        assert_eq!(rig.rounds, [vec![1, 2, 4]]);
        assert_eq!(rig.landed, [vec![1, 2, 4]]);
        let Fate::Dropped(why) = &out.fates[&3] else {
            panic!("{:?}", out.fates)
        };
        assert!(
            why.contains("conflicts with #1, #2 ahead of it") && why.contains("rebase"),
            "{why}"
        );
        assert_eq!(
            conflict_reason(&[], "CONFLICT x\nmore"),
            "does not merge into next: rebase it (CONFLICT x)"
        );
    }

    #[test]
    fn the_driver_notes_a_flaky_red_and_blames_nobody() {
        let mut rig = MockRig {
            flaky: vec![2],
            ..MockRig::default()
        };
        let out = drive(&mut rig, &[1, 2, 3, 4], 1, true);
        assert!(
            out.fates.values().all(|f| matches!(f, Fate::Merged { .. })),
            "{:?}",
            out.fates
        );
        assert!(
            out.log
                .iter()
                .any(|l| l.contains("did not reproduce") && l.contains("flaky")),
            "{:?}",
            out.log
        );
    }

    #[test]
    fn a_filter_that_matches_no_test_is_the_culprit_at_once_not_a_flake() {
        let mut rig = MockRig {
            empty: vec![2],
            ..MockRig::default()
        };
        let out = drive(&mut rig, &[1, 2, 3, 4], 1, true);
        // no bisect, no rerun of #2: the rest is gated again and merges
        assert_eq!(rig.rounds, [vec![1, 2, 3, 4], vec![1, 3, 4]]);
        assert_eq!(rig.landed, [vec![1, 3, 4]]);
        let Fate::Culprit(runs) = &out.fates[&2] else {
            panic!("{:?}", out.fates)
        };
        assert!(runs[0].why.contains("matches no test"), "{}", runs[0].why);
        assert!(
            out.fates
                .iter()
                .filter(|(n, _)| **n != 2)
                .all(|(_, f)| matches!(f, Fate::Merged { flaky: false, .. })),
            "{:?}",
            out.fates
        );
        assert!(
            !out.log.iter().any(|l| l.contains("flaky")),
            "{:?}",
            out.log
        );
        // next's own result is not asked: the red is the manifest's
        assert_eq!(rig.baselines_asked, 0);
    }

    #[test]
    fn the_driver_stops_when_next_moves_under_it() {
        let mut rig = MockRig {
            refuse_land: true,
            ..MockRig::default()
        };
        let out = drive(&mut rig, &[1, 2], 1, true);
        assert!(
            out.fates
                .values()
                .all(|f| matches!(f, Fate::Pending(w) if w.contains("next moved"))),
            "{:?}",
            out.fates
        );
        assert!(rig.cleaned);
    }

    #[test]
    fn a_red_job_also_red_on_next_stops_the_train_with_no_culprit() {
        let mut rig = MockRig {
            bad: vec![3],
            next_baseline: Some(Baseline::Red("job n7 on next 1234abcd".into())),
            ..MockRig::default()
        };
        let out = drive(&mut rig, &[1, 2, 3, 4], 1, true);
        // one round, nothing landed, nobody blamed, the branch cleaned
        assert_eq!(rig.rounds, [vec![1, 2, 3, 4]]);
        assert!(rig.landed.is_empty());
        assert!(rig.cleaned);
        assert!(
            out.fates.values().all(|f| matches!(
                f,
                Fate::Pending(w) if w == "next is red on test-crate crate=gui: fix next first"
            )),
            "{:?}",
            out.fates
        );
        assert_eq!(out.fates.len(), 4);
        let s = summary(&[1, 2, 3, 4], &[], &out);
        assert!(
            s.contains("STOPPED: next is red on test-crate crate=gui: fix next first"),
            "{s}"
        );
        assert!(s.contains("job n7 on next 1234abcd"), "{s}");
        assert!(!s.contains("CULPRIT"), "{s}");
    }

    #[test]
    fn a_red_job_green_on_next_bisects_as_before() {
        let mut rig = MockRig {
            bad: vec![3],
            ..MockRig::default()
        };
        let out = drive(&mut rig, &[1, 2, 3, 4], 1, true);
        assert_eq!(rig.landed, [vec![1, 2], vec![4]]);
        assert!(matches!(out.fates[&3], Fate::Culprit(_)));
        // the same job is looked up once for the whole train
        assert_eq!(rig.baselines_asked, 1);
        assert!(
            out.log
                .iter()
                .any(|l| l.contains("green on next (job n1): bisecting")),
            "{:?}",
            out.log
        );
        assert_eq!(out.next_red, None);
    }

    #[test]
    fn no_result_of_next_bisects_and_says_so() {
        let mut rig = MockRig {
            bad: vec![2],
            next_baseline: Some(Baseline::Unknown("no run of next on the box".into())),
            ..MockRig::default()
        };
        let out = drive(&mut rig, &[1, 2], 1, true);
        assert_eq!(rig.landed, [vec![1]]);
        assert!(matches!(out.fates[&2], Fate::Culprit(_)));
        assert!(
            out.log.iter().any(|l| l.contains(
                "no result of next on test-crate crate=gui to compare with (no run of next on the box): bisecting"
            )),
            "{:?}",
            out.log
        );
    }

    fn job(line: &str) -> crate::manifest::Job {
        let mut words = line.split_whitespace();
        crate::manifest::Job {
            name: words.next().unwrap().into(),
            params: words
                .map(|w| {
                    let (k, v) = w.split_once('=').unwrap();
                    (k.into(), v.into())
                })
                .collect(),
        }
    }

    /// A box that runs the real union of the manifests (`gate::merge`, with
    /// the rechecks `gate::add_rechecks` adds): a test fails when a run
    /// selects it and the pull request that breaks it is in `next` or in
    /// the round. `ignore_rechecks`: the train as it was before rechecks.
    struct FilterRig {
        manifests: Vec<(u64, Vec<crate::manifest::Job>)>,
        /// `(pull request, binary id, test name)`: it breaks that test.
        breaks: Vec<(u64, String, String)>,
        next: Vec<u64>,
        ignore_rechecks: bool,
        added: Vec<String>,
    }

    impl Rig for FilterRig {
        fn round(&mut self, label: &str, prs: &[u64], rechecks: &[Recheck]) -> Round {
            let branch = "gate/train-x";
            let mut jobs: Vec<(u64, Vec<crate::manifest::Job>)> = self
                .manifests
                .iter()
                .filter(|(n, _)| prs.contains(n))
                .cloned()
                .collect();
            let mut report = String::new();
            if !self.ignore_rechecks {
                for l in crate::gate::add_rechecks(&mut jobs, rechecks, branch) {
                    report.push_str(&l);
                    report.push('\n');
                    self.added.push(l);
                }
            }
            let borrowed: Vec<(u64, &[crate::manifest::Job])> =
                jobs.iter().map(|(n, j)| (*n, j.as_slice())).collect();
            let mut red = Vec::new();
            for run in crate::gate::merge(&borrowed, branch) {
                let mut log = String::new();
                for (n, binary, name) in &self.breaks {
                    let probe = Recheck {
                        job: job(&format!("test-crate crate=gui test=it filter={name}")),
                        test: Some((binary.clone(), name.clone())),
                    };
                    let present = self.next.contains(n) || prs.contains(n);
                    if present && crate::gate::covers(std::slice::from_ref(&run), &probe) {
                        let _ = writeln!(log, "        FAIL [   0.01s] {binary} {name}");
                    }
                }
                if !log.is_empty() {
                    red.push(RedRun {
                        job: format!("{} ({label})", run.args.join(" ")),
                        request: crate::gate::request_of(&run.args),
                        why: crate::gate::culprits(&run, &log).1,
                        rechecks: crate::gate::rechecks_of(&run, &log),
                        tests: crate::gate::failed_of(&run, &log),
                        matched_no_test: crate::gate::matched_no_test(&run, &log),
                    });
                }
            }
            Round {
                merged: prs.to_vec(),
                tested: format!("{label}0000000000"),
                red,
                report,
                ..Round::default()
            }
        }

        fn land(&mut self, round: &Round) -> Result<String, String> {
            self.next.extend(&round.merged);
            Ok(round.tested.clone())
        }

        fn baseline(&mut self, _run: &RedRun) -> Baseline {
            Baseline::Green("job n1".into())
        }

        fn clean(&mut self) {}

        fn changed_files(&mut self, _n: u64) -> Vec<String> {
            Vec::new()
        }

        fn test_source(&mut self, _tested: &str, _t: &FailedTest) -> Option<String> {
            None
        }
    }

    /// The 2026-12-02 train: #1 runs the desktop's `it` suite whole, #2
    /// only its own filter, and #2 breaks a test only the whole run selects.
    fn narrow_culprit(ignore_rechecks: bool) -> (FilterRig, Outcome) {
        let mut rig = FilterRig {
            manifests: vec![
                (1, vec![job("test-crate crate=gui test=it")]),
                (
                    2,
                    vec![job(
                        "test-crate crate=gui test=it+lib filter=views+plugins@tests",
                    )],
                ),
            ],
            breaks: vec![(2, "gui::it".into(), "gallery::shows_the_columns".into())],
            next: Vec::new(),
            ignore_rechecks,
            added: Vec::new(),
        };
        let out = drive(&mut rig, &[1, 2], 1, true);
        (rig, out)
    }

    #[test]
    fn a_half_whose_filters_skip_the_red_test_runs_it_and_is_blamed() {
        // before rechecks: #2's own filters skip the test, its half is
        // green, the red called flaky and #2 merged
        let (_, out) = narrow_culprit(true);
        assert!(
            matches!(out.fates[&2], Fate::Merged { .. }),
            "{:?}",
            out.fates
        );
        assert!(out.log.iter().any(|l| l.contains("flaky")), "{:?}", out.log);

        // with rechecks: the half runs the failing test, red, and #2 is
        // the culprit; #1 merged
        let (rig, out) = narrow_culprit(false);
        assert_eq!(rig.next, [1]);
        assert!(matches!(out.fates[&1], Fate::Merged { flaky: false, .. }));
        let Fate::Culprit(runs) = &out.fates[&2] else {
            panic!("{:?}\n{:?}", out.fates, out.log)
        };
        assert!(
            runs[0].why.contains("gallery::shows_the_columns → #2"),
            "{}",
            runs[0].why
        );
        assert!(
            !out.log.iter().any(|l| l.contains("flaky")),
            "{:?}",
            out.log
        );
        assert!(
            out.log
                .iter()
                .any(|l| l.contains("every later round runs gui::it gallery::shows_the_columns")),
            "{:?}",
            out.log
        );
        // #1's half ran the whole suite: nothing added there; #2's run and
        // its rerun each got the test
        assert_eq!(rig.added.len(), 2, "{:?}", rig.added);
        assert!(
            rig.added[0].starts_with(
                "added `test-crate crate=gui test=it filter=gallery::shows_the_columns`"
            ),
            "{}",
            rig.added[0]
        );
    }

    #[test]
    fn a_half_missing_the_red_test_gets_it_and_stays_green_when_it_passes() {
        let mut rig = FilterRig {
            manifests: vec![
                (1, vec![job("test-crate crate=gui test=it")]),
                (2, vec![job("test-crate crate=gui test=it filter=views")]),
            ],
            breaks: Vec::new(),
            next: Vec::new(),
            ignore_rechecks: false,
            added: Vec::new(),
        };
        // a red by chance on a test #2 does not break: added to its half,
        // run, green
        let first = RedRun {
            job: "test-crate crate=gui test=it".into(),
            request: vec!["test-crate".into(), "crate=gui".into(), "test=it".into()],
            why: "gui::it gallery::t → #1".into(),
            rechecks: vec![Recheck {
                job: job("test-crate crate=gui test=it filter=gallery::t"),
                test: Some(("gui::it".into(), "gallery::t".into())),
            }],
            tests: Vec::new(),
            matched_no_test: Vec::new(),
        };
        let mut log = Vec::new();
        let mut rechecks = Vec::new();
        add_rechecks(&mut rechecks, &[first], &mut log);
        let r = rig.round("r2", &[2], &rechecks);
        assert!(r.red.is_empty());
        assert!(
            r.report
                .contains("added `test-crate crate=gui test=it filter=gallery::t`")
        );
    }

    #[test]
    fn a_red_test_in_one_pull_requests_files_blames_it_without_a_rerun() {
        // #3 breaks t3::broken, in src/t3.rs, which only #3 changes
        let files = vec![
            (1, vec!["src/a.rs".into()]),
            (2, vec!["src/b.rs".into()]),
            (3, vec!["src/t3.rs".into(), "src/c.rs".into()]),
            (4, vec!["src/d.rs".into()]),
        ];
        let mut rig = MockRig {
            bad: vec![3],
            files: files.clone(),
            ..MockRig::default()
        };
        let out = drive(&mut rig, &[1, 2, 3, 4], 1, true);
        // one red round, then the rest at once: no bisect, no #3 alone
        assert_eq!(rig.rounds, [vec![1, 2, 3, 4], vec![1, 2, 4]]);
        assert_eq!(rig.landed, [vec![1, 2, 4]]);
        assert!(matches!(out.fates[&3], Fate::Culprit(_)), "{:?}", out.fates);
        for n in [1, 2, 4] {
            assert!(matches!(out.fates[&n], Fate::Merged { flaky: false, .. }));
        }
        let log = out.log.join("\n");
        assert!(log.contains("in src/t3.rs, which only #3 changes"), "{log}");

        // --rerun: the old bisect, #3 gated alone and again
        let mut rig = MockRig {
            bad: vec![3],
            files,
            ..MockRig::default()
        };
        let out = drive(&mut rig, &[1, 2, 3, 4], 1, false);
        // [3, 4] is known red once [1, 2] is green: split without a run
        assert_eq!(
            rig.rounds,
            [vec![1, 2, 3, 4], vec![1, 2], vec![3], vec![3], vec![4]]
        );
        assert!(matches!(out.fates[&3], Fate::Culprit(_)));
    }

    #[test]
    fn a_red_test_in_a_shared_or_unchanged_file_is_bisected() {
        // #2 changes src/t3.rs too: two owners, bisect as before
        let mut rig = MockRig {
            bad: vec![3],
            files: vec![(2, vec!["src/t3.rs".into()]), (3, vec!["src/t3.rs".into()])],
            ..MockRig::default()
        };
        let out = drive(&mut rig, &[1, 2, 3, 4], 1, true);
        assert_eq!(rig.rounds[1], [1, 2]);
        assert!(matches!(out.fates[&3], Fate::Culprit(_)));
        // nobody changes the test's file: bisect
        let mut rig = MockRig {
            bad: vec![3],
            ..MockRig::default()
        };
        drive(&mut rig, &[1, 2, 3, 4], 1, true);
        assert_eq!(rig.rounds[1], [1, 2]);
    }

    #[test]
    fn the_owner_is_one_pull_request_for_every_failing_test() {
        let changed = vec![
            (1, vec!["a.rs".to_string(), "x.rs".to_string()]),
            (2, vec!["b.rs".to_string(), "x.rs".to_string()]),
        ];
        let some = |p: &str| Some(p.to_string());
        assert_eq!(sole_owner(&[some("a.rs")], &changed), Some(1));
        assert_eq!(sole_owner(&[some("a.rs"), some("a.rs")], &changed), Some(1));
        // two pull requests, each owning one failing test
        assert_eq!(sole_owner(&[some("a.rs"), some("b.rs")], &changed), None);
        // a file both change, one nobody changes, a test with no file
        assert_eq!(sole_owner(&[some("x.rs")], &changed), None);
        assert_eq!(sole_owner(&[some("z.rs")], &changed), None);
        assert_eq!(sole_owner(&[some("a.rs"), None], &changed), None);
        assert_eq!(sole_owner(&[], &changed), None);
    }

    #[test]
    fn a_failing_test_is_found_in_its_module_file() {
        let files = [
            "crates/gui/src/lib.rs",
            "crates/gui/src/plugins.rs",
            "crates/gui/src/shell/mod.rs",
            "crates/gui/tests/it/main.rs",
            "crates/gui/tests/it/import_camera.rs",
            "crates/node/tests/survival.rs",
        ];
        let exists = |p: &str| files.contains(&p);
        let t = |binary: &str, name: &str| FailedTest {
            krate: binary.split("::").next().unwrap().into(),
            binary: binary.into(),
            name: name.into(),
        };
        let at = |dir: &str, test: FailedTest| test_source(dir, &test, exists);
        // an inline `mod tests` lives in its parent's file
        assert_eq!(
            at("crates/gui", t("gui", "plugins::tests::x")).as_deref(),
            Some("crates/gui/src/plugins.rs")
        );
        assert_eq!(
            at("crates/gui", t("gui", "shell::tests::y")).as_deref(),
            Some("crates/gui/src/shell/mod.rs")
        );
        assert_eq!(
            at("crates/gui", t("gui", "top_level")).as_deref(),
            Some("crates/gui/src/lib.rs")
        );
        // the desktop's suites: modules of one `it` binary
        assert_eq!(
            at("crates/gui", t("gui::it", "import_camera::x")).as_deref(),
            Some("crates/gui/tests/it/import_camera.rs")
        );
        assert_eq!(
            at("crates/gui", t("gui::it", "other::x")).as_deref(),
            Some("crates/gui/tests/it/main.rs")
        );
        assert_eq!(
            at("crates/node", t("node::survival", "x")).as_deref(),
            Some("crates/node/tests/survival.rs")
        );
        // a binary target, or a target with no file: unknown
        assert_eq!(at("crates/gui", t("gui::bin/helios", "x")), None);
        assert_eq!(at("crates/gui", t("gui::nope", "x")), None);
    }
}
