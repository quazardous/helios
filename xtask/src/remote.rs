//! `cargo xtask bench-remote <job> [key=value...] [--push]`: a job of
//! `tools/bench/Benchfile` on the bench box, its results fetched locally.
//!
//! 1. `box`: is the box there and serving? Unreachable or in maintenance,
//!    the run stops there.
//! 2. With `--push`, the working tree (tracked and untracked files, not the
//!    ignored ones) goes to the box with `push helios-local-<id>-<submit>`,
//!    one name per checkout and per submit, so neither parallel worktrees
//!    nor two runs of one worktree touch each other's tree, and the job
//!    runs on it (`src=helios-local-<id>-<submit>`) instead of the pushed
//!    branch; the tree is removed once its job has ended. egui-pop's jobs
//!    build egui-pop (`egui_pop=`), not this checkout: they get no `src=`.
//! 3. `run <job> [key=value...]`, its log followed; `branch=` defaults to
//!    the current branch (refused when it is `main`: a job sent from the
//!    main checkout by mistake; `branch=main` says it is meant),
//!    `ext_job_id=` to `<project>-<branch>-<job>`, with
//!    a hash of the job's own parameters when it has some (see
//!    `default_ext_job_id`: a resubmission replaces the stale job), and
//!    `priority=` to `high` for egui-pop's jobs (`--priority` sets it). On a
//!    dropped connection, `wait <id>` reattaches. The job followed is the
//!    one its submit line names (`mcu-job: job <id> (job <name> ...)
//!    queued`), and its exit is read from `status <id>` on the box, never
//!    from a job of the same name or another run's output.
//!    Once the job has its id, `health` gives one line on the box (its
//!    capacity, what is in use, the job's own request), then, while the job
//!    waits, its place in the queue: polled at most once a minute, printed
//!    when it changes, silent once the job runs. A box that does not answer
//!    changes nothing to the run.
//! 4. `fetch <id>`, extracted to `target/bench-remote/<id>/` (the job's
//!    `log`, `status`, `request` and `out/`), then a summary.
//!
//! With `--affected` instead of a job, the jobs come from `cargo xtask
//! affected` (its `box_jobs`, computed here against `base=`, `origin/main`
//! by default): each one runs in turn as above, `base=` passed to
//! `test-affected` alone, and a table of their results ends the run. The
//! exit code is the first failure's, else 75 when a job could not be
//! served, else 0.
//!
//! Exit 75 (`EX_TEMPFAIL`) means the box could not serve the job: off,
//! unreachable (ssh exits 255), in maintenance, its GPU gone, or restarted
//! under the job. It prints `bench box unavailable: <reason>` and is never
//! a test failure. Otherwise the exit code is the job's.
//!
//! With `--chain egui-pop` (catalogues, then snapshots, then the gate) or
//! `--chain helios` (lint and test-affected side by side, then with
//! `--release` the release), the steps go to the box at once (`chain
//! --detach`), each waiting on the ones before with `after_ok`; then each
//! is followed in turn as above (`wait <id>`), and a table of their results
//! ends the run (see `chain_steps`). A step skipped because one before it
//! failed ends with 79.
//!
//! `cargo xtask bench-remote queue` prints the box's `queue`: what runs,
//! what waits and why, to read before submitting. `cargo xtask
//! bench-remote cancel <ext_job_id>` stops one of one's own jobs, queued or
//! running (`cancel x:<name>` on the box).
//!
//! The box is `HELIOS_BENCH_HOST` (`user@host`, or `host` for the user
//! `bench-helios`) and the key `HELIOS_BENCH_KEY` (default
//! `~/.ssh/bench-helios`), from the environment or from the untracked
//! `tools/bench/local.env` (`KEY=value` lines). See docs/bench.md.

use std::fmt::Write as _;
use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;

pub const USAGE: &str = "bench-remote failures [--all] | bench-remote why <id> <reason> | bench-remote <job> [key=value...] [--priority high|normal] [--push] | bench-remote egui-pop-gate --train a,b,c (or egui_pop=a+b+c) | bench-remote --affected [base=REF] [key=value...] [--push] | bench-remote --chain egui-pop|helios [--release] [key=value...] [--priority high|normal] [--push] | bench-remote queue | bench-remote cancel <ext_job_id>";

/// Why a job whose branch would be `main` by default is refused.
pub const MAIN_REFUSED: &str = "running from the main checkout; run from your worktree, \
                                or pass branch=main explicitly";

/// The exit code of a job the box could not serve.
pub const EX_TEMPFAIL: u8 = 75;

/// FNV-1a: stable across runs and Rust versions, unlike the std hasher.
fn fnv1a(text: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in text.bytes() {
        h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
    }
    h
}

/// The name local code is pushed under, at `/work/<name>` on the box: one
/// per checkout (a hash of its path) and per submit (`submit`, from
/// `submit_token`), so two worktrees pushing at once do not overwrite each
/// other's code, and a run that ends (or is replaced) removes its own tree,
/// never the one a newer run of the same worktree still waits to copy.
/// At most 30 characters: the box takes names up to 31.
fn pushed_name(root: &Path, submit: &str) -> String {
    format!(
        "helios-local-{:08x}-{:08x}",
        fnv1a(&root.to_string_lossy()),
        fnv1a(submit)
    )
}

/// What tells one submit from another: the time, the process and a count
/// within it, so two submits never share a pushed tree.
fn submit_token() -> String {
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(
        "{nanos}-{}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    )
}

/// Whether the job builds egui-pop (its `egui-pop-*` jobs and their chain,
/// on `egui_pop=`'s branch) rather than this Helios checkout. Their
/// Benchfile jobs read `src=` as a pushed egui-pop tree: a Helios tree
/// there replaced egui-pop's code with Helios's (2026-11-21).
pub fn builds_egui_pop(req: &Request) -> bool {
    req.job.starts_with(EGUI_POP_JOB) || req.chain == Some(Chain::EguiPop)
}

/// `--push` on a job that builds egui-pop sends nothing: this checkout is
/// not what it builds. Says so and turns `push` off; `true` when it did.
pub fn drop_foreign_push(req: &mut Request) -> bool {
    if !(req.push && builds_egui_pop(req)) {
        return false;
    }
    eprintln!(
        "bench-remote: --push ignored: this job builds egui-pop's branch (egui_pop=), \
         not this Helios checkout; push that branch to GitHub instead"
    );
    req.push = false;
    true
}

/// The `src=` a submit passes: the tree pushed for it, for a `--push` run
/// of a job that builds this checkout; none otherwise.
pub fn pushed_src(req: &Request, root: &Path, submit: &str) -> Option<String> {
    (req.push && !builds_egui_pop(req)).then(|| pushed_name(root, submit))
}

/// The prefix of egui-pop's jobs in the Benchfile.
const EGUI_POP_JOB: &str = "egui-pop-";

/// The longest `ext_job_id` the box accepts.
const EXT_ID_MAX: usize = 64;

/// The parameters that say where a job runs or how it is queued, not what
/// it runs, left out of the hash that tells a job's runs apart; with
/// `base=` and `crates=`, whose selection changes with each push of a
/// branch: its `test-affected` stays one run that a new push replaces.
const ROUTING_PARAMS: &[&str] = &[
    "base",
    "crates",
    "branch",
    "egui_pop",
    "src",
    "priority",
    "ext_job_id",
    "after",
    "after_ok",
];

/// The name a job is submitted under when none is given (`ext_job_id=`):
/// `<project>-<branch>-<job>`, egui-pop's jobs named after their
/// `egui_pop=` branch (`main` by default, as in the Benchfile) and without
/// their `egui-pop-` prefix. When the job has parameters of its own
/// (`crate=`, `test=`, `filter=`...), a short hash of them follows the job
/// (`helios-<branch>-test-crate-<hash>`), so two different runs on one
/// branch (two crates, two filters) keep apart. Resubmitting the same job
/// with the same parameters gives the same name, which replaces it while it
/// is queued or running: a run made stale by a rebase does not pile up
/// behind the new one.
pub fn default_ext_job_id(job: &str, params: &[(String, String)]) -> String {
    let param = |key: &str| {
        params
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    };
    let (project, branch, step) = match job.strip_prefix(EGUI_POP_JOB) {
        Some(step) => ("egui-pop", param("egui_pop").unwrap_or("main"), step),
        None => ("helios", param("branch").unwrap_or("main"), job),
    };
    let mut own: Vec<String> = params
        .iter()
        .filter(|(k, _)| !ROUTING_PARAMS.contains(&k.as_str()))
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    if own.is_empty() {
        return ext_job_id(project, branch, step);
    }
    own.sort();
    let step = format!("{step}-{:08x}", fnv1a(&own.join(" ")));
    ext_job_id(project, branch, &step)
}

/// An `ext_job_id=` given by hand, made acceptable to the box: other
/// characters become `-`, a name too long is cut and a hash of the whole
/// added, a name that does not start with a letter or digit gets an `x`.
pub fn clean_ext_job_id(name: &str) -> String {
    if name.is_empty() {
        return String::new();
    }
    let mut out: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._-".contains(c) {
                c
            } else {
                '-'
            }
        })
        .collect();
    if !out.starts_with(|c: char| c.is_ascii_alphanumeric()) {
        out.insert(0, 'x');
    }
    if out.len() > EXT_ID_MAX {
        let hash = format!("-{:08x}", fnv1a(name));
        out.truncate(EXT_ID_MAX - hash.len());
        out.push_str(&hash);
    }
    out
}

/// `<project>-<branch>-<step>` as the box accepts an `ext_job_id`: letters,
/// digits and `. _ -`, a letter or digit first, 64 characters at most. Other
/// characters become `-`; a branch too long for the room left is cut and a
/// hash of the whole name added, so two long branches keep apart.
pub fn ext_job_id(project: &str, branch: &str, step: &str) -> String {
    let clean = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || "._-".contains(c) {
                    c
                } else {
                    '-'
                }
            })
            .collect()
    };
    let (project, branch, step) = (clean(project), clean(branch), clean(step));
    let full = format!("{project}-{branch}-{step}");
    let mut name = if full.len() <= EXT_ID_MAX {
        full
    } else {
        let hash = format!("{:08x}", fnv1a(&full));
        let room = EXT_ID_MAX.saturating_sub(project.len() + step.len() + hash.len() + 3);
        let cut = branch[..room.min(branch.len())].trim_end_matches(['-', '.', '_']);
        let mut name = format!("{project}-{cut}-{hash}-{step}");
        name.truncate(EXT_ID_MAX);
        name
    };
    if !name.starts_with(|c: char| c.is_ascii_alphanumeric()) {
        name.insert(0, 'x');
        name.truncate(EXT_ID_MAX);
    }
    name
}

/// The priority a job asks for when none is given: egui-pop's jobs first.
fn default_priority(job: &str) -> Option<&'static str> {
    job.starts_with(EGUI_POP_JOB).then_some("high")
}

/// The box's user when `HELIOS_BENCH_HOST` names a host only.
const DEFAULT_USER: &str = "bench-helios";

/// How many times a lost job is reattached to, and the pause before each.
const REATTACH: u32 = 5;
const REATTACH_PAUSE: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Request {
    pub job: String,
    pub params: Vec<(String, String)>,
    pub push: bool,
    /// The jobs come from `cargo xtask affected`: `job` is empty.
    pub affected: bool,
    /// A chain of jobs (`--chain`): `job` is empty.
    pub chain: Option<Chain>,
    /// `expect=fail`: a reproduction meant to fail (before a fix); kept
    /// here, not sent to the box.
    pub expect_fail: bool,
}

/// The usual sequences of a branch, submitted together (`--chain`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chain {
    /// An egui-pop branch (`egui_pop=`): catalogues, then snapshots, then
    /// the gate, each only when the one before succeeded.
    EguiPop,
    /// A Helios branch: lint and test-affected side by side, then with
    /// `--release` the release once both succeeded.
    Helios { release: bool },
}

impl Request {
    fn param(&self, key: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
}

/// A job or parameter name, as the box accepts it.
fn valid_name(s: &str) -> bool {
    let mut chars = s.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// A parameter value, as the box accepts it: `[A-Za-z0-9._/@+-]`.
fn valid_value(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._/@+-".contains(c))
}

/// `filter=` as the box can carry it: its values are limited to
/// `[A-Za-z0-9._/@+-]`, so a test path's `::` travels as `@` and a space
/// (several name filters) as `+`; the Benchfile's test jobs turn them back
/// (`f="${filter:-}"; f="${f//@/::}"; f="${f//+/ }"`). Test names hold
/// neither `@` nor `+`. `None` when another character is in the way.
pub fn encode_filter(filter: &str) -> Option<String> {
    let encoded = filter.trim().replace("::", "@");
    let encoded = encoded.split_whitespace().collect::<Vec<_>>().join("+");
    valid_value(&encoded).then_some(encoded)
}

/// A parameter's value: `after=` and `after_ok=` take job ids or
/// `x:<ext_job_id>`, separated by commas; `priority=` is `high` or `normal`.
fn valid_param(key: &str, value: &str) -> bool {
    match key {
        "after" | "after_ok" => value.split(',').all(|r| {
            valid_value(r.strip_prefix("x:").unwrap_or(r)) && !r.contains(['/', '@', '+'])
        }),
        "priority" => matches!(value, "high" | "normal"),
        _ => valid_value(value),
    }
}

/// A job name, as the box accepts it: `[a-z][a-z0-9-]*`.
fn valid_job(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

pub fn parse_args(args: &[&str]) -> Option<Request> {
    let mut job = None;
    let mut params: Vec<(String, String)> = Vec::new();
    let mut push = false;
    let mut affected = false;
    let mut chain = None;
    let mut release = false;
    let mut train: Option<String> = None;
    let mut args = args.iter();
    while let Some(a) = args.next() {
        if *a == "--train" {
            // `--train a,b,c`: the same as `egui_pop=a+b+c`
            if train.is_some() {
                return None;
            }
            train = Some(args.next()?.split(',').collect::<Vec<_>>().join("+"));
        } else if *a == "--push" {
            push = true;
        } else if *a == "--affected" {
            affected = true;
        } else if *a == "--release" {
            release = true;
        } else if *a == "--chain" {
            if chain.is_some() {
                return None;
            }
            chain = Some(match *args.next()? {
                "egui-pop" => Chain::EguiPop,
                "helios" => Chain::Helios { release: false },
                _ => return None,
            });
        } else if *a == "--priority" {
            // the same as priority=, given once either way
            let v = args.next()?;
            if !valid_param("priority", v) || params.iter().any(|(p, _)| p == "priority") {
                return None;
            }
            params.push(("priority".into(), (*v).to_string()));
        } else if let Some((k, v)) = a.split_once('=') {
            // a test path (`a::b`) or several filters (`a b`), encoded for the box
            let filter;
            let v = if k == "filter" {
                filter = encode_filter(v)?;
                filter.as_str()
            } else {
                v
            };
            // a name of one's own, made acceptable to the box
            let id;
            let v = if k == "ext_job_id" {
                id = clean_ext_job_id(v);
                id.as_str()
            } else {
                v
            };
            if !valid_name(k) || !valid_param(k, v) || params.iter().any(|(p, _)| p == k) {
                return None;
            }
            params.push((k.to_string(), v.to_string()));
        } else if job.is_none() && valid_job(a) {
            job = Some((*a).to_string());
        } else {
            return None;
        }
    }
    // `src` is how --push points the job at the pushed code
    if push && params.iter().any(|(k, _)| k == "src") {
        return None;
    }
    let chain = match chain {
        Some(Chain::Helios { .. }) => Some(Chain::Helios { release }),
        Some(Chain::EguiPop) if !release => Some(Chain::EguiPop),
        None if !release => None,
        _ => return None,
    };
    // a chain names its steps and links them itself
    let linked = ["ext_job_id", "after", "after_ok"];
    if chain.is_some() && params.iter().any(|(k, _)| linked.contains(&k.as_str())) {
        return None;
    }
    let job = match (job, affected, chain) {
        (Some(job), false, None) => job,
        (None, true, None) | (None, false, Some(_)) => String::new(),
        _ => return None,
    };
    let expect_fail = params.iter().any(|(k, v)| k == "expect" && v == "fail");
    params.retain(|(k, _)| k != "expect");
    let params = egui_pop_train(&job, params, train)?;
    Some(Request {
        job,
        params,
        push,
        affected,
        chain,
        expect_fail,
    })
}

/// The job egui-pop's trains run.
const EGUI_POP_GATE: &str = "egui-pop-gate";

/// An egui-pop train: `egui-pop-gate --train a,b,c` or `egui_pop=a+b+c`
/// becomes `egui_pop=next train=a+b+c`, the gate's whole suite once on
/// next with the branches merged in order (the Benchfile's
/// `egui-pop-gate`). `train=` is a parameter of the job's own, so the
/// train's name (`egui-pop-next-gate-<hash>`) differs from next's gate and
/// from another train's. `None`: a train for another job, a train with
/// `egui_pop=` given besides, an empty or doubled branch, or `train=` by
/// hand. Other requests pass unchanged.
pub fn egui_pop_train(
    job: &str,
    mut params: Vec<(String, String)>,
    train: Option<String>,
) -> Option<Vec<(String, String)>> {
    let spelled = params
        .iter()
        .position(|(k, v)| k == "egui_pop" && v.contains('+'));
    if params.iter().any(|(k, _)| k == "train") {
        return None;
    }
    let branches = match (train, spelled) {
        (None, None) => return Some(params),
        (Some(t), None) if !params.iter().any(|(k, _)| k == "egui_pop") => t,
        (None, Some(i)) => params.remove(i).1,
        _ => return None,
    };
    let list: Vec<&str> = branches.split('+').collect();
    let unique: std::collections::BTreeSet<&str> = list.iter().copied().collect();
    if job != EGUI_POP_GATE
        || list.iter().any(|b| b.is_empty() || !valid_value(b))
        || unique.len() != list.len()
    {
        return None;
    }
    params.push(("egui_pop".into(), "next".into()));
    params.push(("train".into(), branches));
    Some(params)
}

/// What the box said of itself: the first line of `box`.
#[derive(Debug, PartialEq, Eq)]
pub enum BoxState {
    Ok,
    Degraded(String),
    Maintenance(String),
}

pub fn box_state(first_line: &str) -> BoxState {
    let line = first_line.trim();
    if line == "ok" {
        BoxState::Ok
    } else if let Some(reason) = line.strip_prefix("maintenance:") {
        BoxState::Maintenance(reason.trim().to_string())
    } else {
        let reason = line.strip_prefix("degraded:").unwrap_or(line);
        BoxState::Degraded(reason.trim().to_string())
    }
}

/// What an ssh command's exit code means.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The command ended with this code.
    Exit(u8),
    /// The box could not serve the job (exit 75).
    Unavailable,
    /// ssh itself failed (exit 255, or killed): the box is off, the
    /// network is down, or the connection dropped.
    Lost,
}

pub fn classify(code: Option<i32>) -> Outcome {
    match code {
        Some(75) => Outcome::Unavailable,
        Some(255) | None => Outcome::Lost,
        Some(c) => Outcome::Exit(u8::try_from(c).unwrap_or(1)),
    }
}

/// A line from the box's job runner, without its prefix: `mcu-job: ` since
/// the box was renamed, `bench-job: ` before (and on older logins).
fn job_line(line: &str) -> Option<&str> {
    line.strip_prefix("mcu-job: ")
        .or_else(|| line.strip_prefix("bench-job: "))
}

/// The id in `mcu-job: job <id> (job build branch=main) queued`.
pub fn queued_id(line: &str) -> Option<&str> {
    let rest = job_line(line)?.strip_prefix("job ")?;
    let id = rest.split_whitespace().next()?;
    valid_id(id).then_some(id)
}

/// The id of the job a `run <job>` submitted, from the box's submit
/// line `mcu-job: job <id> (job <job> ...) queued`: the first line naming
/// that job. A `first` prerequisite's line (another job name) is passed
/// over, and so is anything the job's own log prints later.
pub fn submitted_id<'a>(lines: &'a [String], job: &str) -> Option<&'a str> {
    lines.iter().find_map(|l| submit_line_id(l, job))
}

/// The id in one submit line, when it names `job`.
fn submit_line_id<'a>(line: &'a str, job: &str) -> Option<&'a str> {
    let id = queued_id(line)?;
    let rest = job_line(line)?.strip_prefix("job ")?.strip_prefix(id)?;
    let named = rest.trim_start().strip_prefix("(job ")?;
    let name = named.split([' ', ')']).next()?;
    (name == job).then_some(id)
}

/// The exit code `status <id> --json` gives a job that ended (`"state":
/// "exit 1"`, `"exit 130 (cancelled)"`); `None` while it waits or runs,
/// or for an answer about another job.
pub fn status_exit(status: &Value, id: &str) -> Option<i32> {
    if status["id"].as_str().is_some_and(|s| s != id) {
        return None;
    }
    status["state"]
        .as_str()?
        .strip_prefix("exit ")?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// What the client concludes about a job it followed.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The job ended, with this outcome.
    Ended(Outcome),
    /// The box says the job has not ended: follow it again.
    Pending,
}

/// A followed job's result, by its id: the box's `status <id>` when it
/// answered (`status`), else the `mcu-job: <id> exit <n>` line its
/// follower printed, else the exit code of that follower (`code`, never
/// lost here). Another job's exit line, of the same name or not, counts
/// for nothing.
pub fn job_verdict(
    id: &str,
    status: Option<&Value>,
    lines: &[String],
    code: Option<i32>,
) -> Verdict {
    let ended = |c: i32| match c {
        75 => Outcome::Unavailable,
        c => Outcome::Exit(u8::try_from(c).unwrap_or(1)),
    };
    if let Some(status) = status.filter(|s| s["state"].is_string()) {
        return status_exit(status, id).map_or(Verdict::Pending, |c| Verdict::Ended(ended(c)));
    }
    let line = lines.iter().rev().find_map(|l| final_exit(l, id));
    Verdict::Ended(line.map_or_else(|| classify(code), ended))
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// The job's exit code in its last line, `mcu-job: <id> exit <n>`.
pub fn final_exit(line: &str, id: &str) -> Option<i32> {
    job_line(line)?
        .strip_prefix(id)?
        .trim()
        .strip_prefix("exit ")?
        .trim()
        .parse()
        .ok()
}

/// The reason a job could not be served, from the lines the box printed:
/// its `unavailable:` message, else its last `bench:` line.
pub fn unavailable_reason(lines: &[String]) -> String {
    let unavailable = lines
        .iter()
        .rev()
        .find_map(|l| job_line(l)?.strip_prefix("unavailable: "));
    let last = || {
        lines
            .iter()
            .rev()
            .find_map(|l| l.strip_prefix("bench: "))
            .filter(|l| !l.starts_with("cost") && !l.starts_with("memory"))
    };
    unavailable
        .or_else(last)
        .map_or_else(|| "no reason given".into(), |r| r.trim().to_string())
}

/// `user@host` from what the configuration gives.
pub fn destination(host: &str) -> String {
    if host.contains('@') {
        host.to_string()
    } else {
        format!("{DEFAULT_USER}@{host}")
    }
}

/// `KEY=value` lines; blank lines and `#` comments skipped, quotes removed.
pub fn read_env(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let l = l.trim();
        let l = l.strip_prefix("export ").unwrap_or(l);
        let (k, v) = l.split_once('=')?;
        (k.trim() == key && !l.starts_with('#'))
            .then(|| v.trim().trim_matches(|c| c == '"' || c == '\'').to_string())
            .filter(|v| !v.is_empty())
    })
}

#[derive(Clone)]
pub(crate) struct Bench {
    destination: String,
    key: Option<PathBuf>,
}

impl Bench {
    pub(crate) fn configure(root: &Path) -> Result<Bench, String> {
        // a fresh worktree has no local.env of its own: fall back to the main
        // checkout's (the repository's common directory's parent)
        let local = std::fs::read_to_string(root.join("tools/bench/local.env"))
            .or_else(|_| {
                let common = git(
                    root,
                    &["rev-parse", "--path-format=absolute", "--git-common-dir"],
                )
                .ok_or_else(|| std::io::Error::other("no git"))?;
                let main = Path::new(&common).parent().unwrap_or(root).to_path_buf();
                std::fs::read_to_string(main.join("tools/bench/local.env"))
            })
            .unwrap_or_default();
        let get = |key: &str| {
            std::env::var(key)
                .ok()
                .filter(|v| !v.is_empty())
                .or_else(|| read_env(&local, key))
        };
        let host = get("HELIOS_BENCH_HOST")
            .ok_or("no bench box: set HELIOS_BENCH_HOST (or write it in tools/bench/local.env)")?;
        let key = get("HELIOS_BENCH_KEY").map(PathBuf::from).or_else(|| {
            let home = std::env::var_os("HOME")?;
            let key = Path::new(&home).join(".ssh").join(DEFAULT_USER);
            key.exists().then_some(key)
        });
        Ok(Bench {
            destination: destination(&host),
            key,
        })
    }

    pub(crate) fn ssh(&self, connect_timeout: u32, args: &[&str]) -> Command {
        let mut c = Command::new("ssh");
        if let Some(key) = &self.key {
            // Only this key: an agent offering its own keys first can use
            // up the server's tries ("Too many authentication failures").
            c.arg("-i").arg(key).args(["-o", "IdentitiesOnly=yes"]);
        }
        c.args(["-o", "BatchMode=yes", "-o"])
            .arg(format!("ConnectTimeout={connect_timeout}"))
            .args([
                "-o",
                "ServerAliveInterval=30",
                "-o",
                "ServerAliveCountMax=4",
            ])
            .arg(&self.destination)
            .args(args);
        c
    }
}

fn unavailable(reason: &str) -> u8 {
    eprintln!("bench box unavailable: {reason}");
    EX_TEMPFAIL
}

/// What `follow` calls on each line the box prints, from either stream.
type OnLine = Arc<dyn Fn(&str) + Send + Sync>;

/// Runs a box command, its output streamed to ours and kept.
fn follow(cmd: &mut Command, on_line: &OnLine) -> (Option<i32>, Vec<String>) {
    let mut child = match cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() {
        Ok(c) => c,
        Err(e) => return (Some(255), vec![format!("cannot run ssh: {e}")]),
    };
    let lines = Arc::new(Mutex::new(Vec::new()));
    let stderr = child.stderr.take().map(|err| {
        let lines = Arc::clone(&lines);
        let on_line = Arc::clone(on_line);
        std::thread::spawn(move || {
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                eprintln!("{line}");
                on_line(&line);
                lines.lock().unwrap().push(line);
            }
        })
    });
    if let Some(out) = child.stdout.take() {
        let mut stdout = std::io::stdout();
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            let _ = writeln!(stdout, "{line}");
            on_line(&line);
            lines.lock().unwrap().push(line);
        }
    }
    let code = child.wait().ok().and_then(|s| s.code());
    if let Some(t) = stderr {
        let _ = t.join();
    }
    let lines = std::mem::take(&mut *lines.lock().unwrap());
    (code, lines)
}

/// Asks `box`; `Err` carries the reason it cannot serve.
fn check_box(b: &Bench) -> Result<(), String> {
    let out = b
        .ssh(5, &["box"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run ssh: {e}"))?;
    if classify(out.status.code()) == Outcome::Lost {
        let why = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "unreachable ({}): {}",
            b.destination,
            why.lines().last().unwrap_or("ssh failed").trim()
        ));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    match box_state(text.lines().next().unwrap_or("")) {
        BoxState::Ok => Ok(()),
        BoxState::Maintenance(why) => Err(format!("the box is in maintenance: {why}")),
        // the box refuses a job that needs what is missing, with exit 75
        BoxState::Degraded(why) => {
            eprintln!("bench-remote: the box is degraded ({why}); trying anyway");
            Ok(())
        }
    }
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The current branch, `None` on a detached HEAD.
fn current_branch(root: &Path) -> Option<String> {
    git(root, &["rev-parse", "--abbrev-ref", "HEAD"]).filter(|b| b != "HEAD")
}

/// The branch to run on when none is given: the current one, with or
/// without `--push`. With `--push` the box still checks the branch out
/// from GitHub (its Benchfile, its target cache) before building the
/// pushed code, so it is never swapped for main: a branch only this
/// checkout has would build main's tree in the check (a new crate missing).
///
/// `main` is refused: a job sent from the main checkout by mistake (a `cd`
/// into the worktree lost in a shell grouping) runs main's code and wastes
/// box time. A run that really wants main says so with `branch=main`, which
/// never comes here.
pub fn branch_for(current: Option<&str>, push: bool) -> Result<String, String> {
    match current {
        Some("main") => Err(MAIN_REFUSED.into()),
        Some(b) if !b.is_empty() && b != "HEAD" => Ok(b.to_string()),
        _ if push => Err(
            "--push needs a named branch and this checkout is on a detached \
                          HEAD: check one out (git switch -c <name>) or give branch=<branch>"
                .into(),
        ),
        _ => Err("no current branch (detached HEAD): give branch=<branch>".into()),
    }
}

/// With `--push`, the branch GitHub must have for the box to check it out:
/// the current branch is pushed to origin when origin lacks it; another
/// branch origin lacks is refused.
fn ensure_on_origin(root: &Path, branch: &str) -> Result<(), String> {
    let on_origin = |b: &str| {
        git(
            root,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/remotes/origin/{b}"),
            ],
        )
        .is_some()
    };
    if on_origin(branch) {
        return Ok(());
    }
    if current_branch(root).as_deref() != Some(branch) {
        return Err(format!(
            "origin has no branch `{branch}`: push it first, or run from it"
        ));
    }
    eprintln!(
        "bench-remote: origin has no branch `{branch}`: pushing it (git push -u origin {branch})"
    );
    git(root, &["push", "--quiet", "-u", "origin", branch])
        .map(drop)
        .ok_or_else(|| format!("git push -u origin {branch} failed: push the branch first"))
}

/// Warns when the box will check out the current branch but not what is
/// here: unpushed commits or uncommitted changes. Another branch, named
/// on purpose, runs as GitHub has it without a word.
fn warn_unpushed(root: &Path, branch: &str) {
    if current_branch(root).as_deref() != Some(branch) {
        return;
    }
    let local = git(root, &["rev-parse", "HEAD"]);
    let remote = git(
        root,
        &["rev-parse", &format!("refs/remotes/origin/{branch}")],
    );
    if local != remote || git(root, &["status", "--porcelain"]).is_some_and(|s| !s.is_empty()) {
        eprintln!(
            "bench-remote: the box runs origin/{branch} as GitHub has it, not this checkout \
             (push the branch first, or use --push)"
        );
    }
}

/// Sends the working tree under `name`, or an empty tar to remove it.
fn push(b: &Bench, root: &Path, name: &str, empty: bool) -> Result<(), String> {
    let mut files = Vec::new();
    if !empty {
        let list = git(root, &["ls-files", "-z", "-co", "--exclude-standard"])
            .ok_or("git ls-files failed")?;
        files.extend(
            list.split('\0')
                .filter(|p| !p.is_empty() && root.join(p).is_file())
                .map(str::to_string),
        );
    }
    let mut tar = Command::new("tar")
        .args(["--null", "-T", "-", "-cf", "-"])
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run tar: {e}"))?;
    let mut stdin = tar.stdin.take().expect("piped");
    let writer = std::thread::spawn(move || {
        for f in files {
            let _ = stdin.write_all(f.as_bytes());
            let _ = stdin.write_all(b"\0");
        }
    });
    let out = b
        .ssh(10, &["push", name])
        .stdin(tar.stdout.take().expect("piped"))
        .output()
        .map_err(|e| format!("cannot run ssh: {e}"))?;
    let _ = writer.join();
    let _ = tar.wait();
    match classify(out.status.code()) {
        Outcome::Exit(0) => {
            print!("{}", String::from_utf8_lossy(&out.stdout));
            Ok(())
        }
        Outcome::Lost | Outcome::Unavailable => {
            Err(format!("push failed: unreachable ({})", b.destination))
        }
        Outcome::Exit(c) => Err(format!(
            "push failed (exit {c}): {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )),
    }
}

/// The box's name for a branch's sub-directory of a storage keyed on
/// `${branch}`, as `storage list` shows it and `storage rm` takes it: each
/// `/` of the branch becomes `_` (`target/gate_train-1` for `gate/train-1`).
pub fn storage_key(storage: &str, branch: &str) -> String {
    format!("{storage}/{}", branch.replace('/', "_"))
}

/// Removes `branch`'s Helios target directory on the box (`target/<sub>`),
/// so a deleted gate branch frees its 15 GB now rather than at the box's
/// next housekeeping. Best effort: a failure leaves it to the housekeeping.
pub fn drop_branch_target(root: &Path, branch: &str) {
    if let Ok(bench) = Bench::configure(root) {
        let _ = bench
            .ssh(30, &["storage", "rm", &storage_key("target", branch)])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

/// Where a job's results go: `target/bench-remote/<id>/` of the checkout
/// the command runs in (the git toplevel of the current directory, else
/// `root`), whatever `CARGO_TARGET_DIR` says: a folder shared by several
/// worktrees would mix their results, and the agent looks in its own.
pub fn results_dir(toplevel: Option<&Path>, root: &Path, id: &str) -> PathBuf {
    toplevel
        .unwrap_or(root)
        .join("target")
        .join("bench-remote")
        .join(id)
}

/// Fetches a job's results into `results_dir`.
fn fetch(b: &Bench, root: &Path, id: &str) -> Result<PathBuf, String> {
    let toplevel = std::env::current_dir()
        .ok()
        .and_then(|cwd| git(&cwd, &["rev-parse", "--show-toplevel"]))
        .map(PathBuf::from);
    let dir = results_dir(toplevel.as_deref(), root, id);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut ssh = b
        .ssh(10, &["fetch", id])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run ssh: {e}"))?;
    let extracted = Command::new("tar")
        .arg("-x")
        .arg("-C")
        .arg(&dir)
        .stdin(ssh.stdout.take().expect("piped"))
        .status();
    let fetched = ssh.wait().ok().and_then(|s| s.code());
    if fetched != Some(0) || !extracted.is_ok_and(|s| s.success()) {
        return Err(format!("could not fetch the results of {id}"));
    }
    Ok(dir)
}

/// `12m05s`.
fn minutes(secs: u64) -> String {
    format!("{}m{:02}s", secs / 60, secs % 60)
}

/// The time a job took, split into its wait and its run when the box says
/// how long it ran (`conditions.json`'s `seconds`): `40m00s (queued
/// 30m00s, ran 10m00s)`. The wait is the rest, from the submit here to the
/// start: the queue, and the Benchfile's `first` check run before it.
pub fn time_split(took: u64, ran: Option<f64>) -> String {
    match ran {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a job's seconds, positive and far below u64::MAX"
        )]
        Some(r) if r.is_finite() && r >= 0.0 => {
            let ran = (r.round() as u64).min(took);
            format!(
                "{} (queued {}, ran {})",
                minutes(took),
                minutes(took - ran),
                minutes(ran)
            )
        }
        _ => minutes(took),
    }
}

/// How long the job ran on the box, from its `conditions.json`.
fn ran_seconds(json: &str) -> Option<f64> {
    serde_json::from_str::<Value>(json)
        .ok()?
        .get("seconds")?
        .as_f64()
}

fn summary(req: &Request, id: &str, code: u8, took: Duration, dir: Option<&Path>) {
    let params: Vec<String> = req.params.iter().map(|(k, v)| format!("{k}={v}")).collect();
    let ran = dir
        .and_then(|d| std::fs::read_to_string(d.join("conditions.json")).ok())
        .and_then(|text| ran_seconds(&text));
    println!(
        "\nbench-remote: {} {} (job {id}): {} in {}",
        req.job,
        params.join(" "),
        if code == 0 {
            "ok".into()
        } else {
            format!("exit {code}")
        },
        time_split(took.as_secs(), ran)
    );
    let Some(dir) = dir else { return };
    println!("bench-remote: results in {}", dir.display());
    if let Some(warning) = std::fs::read_to_string(dir.join("conditions.json"))
        .ok()
        .and_then(|text| conditions_warning(&text))
    {
        println!("bench-remote: {warning}");
    }
    let mut files: Vec<String> = std::fs::read_dir(dir.join("out"))
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    if !files.is_empty() {
        println!("bench-remote: out/ has {}", files.join(", "));
    }
}

/// The warning to print when the box says a run's conditions were not
/// comparable (throttled, another tenant, ...): its timings must not be
/// compared with other runs. `None` for a comparable run or an unreadable file.
fn conditions_warning(json: &str) -> Option<String> {
    let c: serde_json::Value = serde_json::from_str(json).ok()?;
    if c.get("comparable")?.as_bool()? {
        return None;
    }
    let mut why: Vec<String> = c
        .get("flags")
        .and_then(|f| f.as_array())
        .map(|f| {
            f.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    if let Some(n) = c.get("throttle_events").and_then(serde_json::Value::as_u64) {
        why.push(format!("{n} throttle events"));
    }
    if let Some(t) = c
        .pointer("/cpu_temp/max")
        .and_then(serde_json::Value::as_f64)
    {
        why.push(format!("cpu {t:.0} °C max"));
    }
    Some(format!(
        "NOT comparable ({}): do not compare this run's timings",
        if why.is_empty() {
            "the box says so".into()
        } else {
            why.join(", ")
        }
    ))
}

/// `help`, `--help` or `-h` anywhere in the arguments: the client's usage,
/// never a job (the box would refuse one named `help`).
pub fn wants_help(args: &[&str]) -> bool {
    args.iter().any(|a| matches!(*a, "help" | "--help" | "-h"))
}

/// The jobs a Benchfile declares (`[jobs.<name>]`), in its order.
pub fn benchfile_jobs(benchfile: &str) -> Vec<String> {
    benchfile
        .lines()
        .filter_map(|l| l.trim().strip_prefix("[jobs.")?.strip_suffix(']'))
        .map(str::to_string)
        .collect()
}

/// Why a job is refused here before anything goes to the box: a name the
/// Benchfile does not declare, with the list of the ones it does.
pub fn unknown_job(job: &str, benchfile: &str) -> Option<String> {
    let jobs = benchfile_jobs(benchfile);
    (!jobs.is_empty() && !jobs.iter().any(|j| j == job)).then(|| {
        format!(
            "no job `{job}` in tools/bench/Benchfile; the jobs: {}",
            jobs.join(", ")
        )
    })
}

pub fn run(root: &Path, args: &[&str]) -> Option<ExitCode> {
    if wants_help(args) && !matches!(args, ["why", ..]) {
        for form in USAGE.split(" | ") {
            println!("{form}");
        }
        println!("Jobs and their parameters: tools/bench/Benchfile; the box: docs/bench.md.");
        return Some(ExitCode::SUCCESS);
    }
    match args {
        ["failures"] => return Some(ExitCode::from(failures(false))),
        ["failures", "--all"] => return Some(ExitCode::from(failures(true))),
        ["why", id, reason @ ..] if !reason.is_empty() => {
            return Some(match why(root, id, &reason.join(" ")) {
                Ok(code) => ExitCode::from(code),
                Err(e) => crate::fail(&[e]),
            });
        }
        _ => {}
    }
    if let ["cancel", rest @ ..] = args {
        let Some(name) = parse_cancel(rest) else {
            eprintln!("bench-remote: usage: bench-remote cancel <ext_job_id>");
            return Some(ExitCode::from(2));
        };
        return Some(match cancel(root, &name) {
            Ok(code) => ExitCode::from(code),
            Err(e) => crate::fail(&[e]),
        });
    }
    if args == ["queue"] {
        return Some(match queue(root) {
            Ok(code) => ExitCode::from(code),
            Err(e) => crate::fail(&[e]),
        });
    }
    let mut req = parse_args(args)?;
    if !req.job.is_empty()
        && let Ok(benchfile) = std::fs::read_to_string(root.join("tools/bench/Benchfile"))
        && let Some(why) = unknown_job(&req.job, &benchfile)
    {
        eprintln!("bench-remote: not queued: {why}");
        return Some(ExitCode::from(EX_PREFLIGHT));
    }
    let linked = root.join(".git").is_file();
    let shared = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from);
    if let Some(w) = shared_target_warning(linked, shared.as_deref(), root) {
        eprintln!("bench-remote: {w}");
    }
    let result = if req.affected {
        affected(root, &req)
    } else if let Some(c) = req.chain {
        chain(root, &mut req, c)
    } else {
        remote(root, &mut req)
    };
    Some(match result {
        Ok(code) => ExitCode::from(code),
        Err(e) => crate::fail(&[e]),
    })
}

/// Whether a parameter goes to `job`: `base=` and `crates=` belong to
/// `test-affected` alone.
fn param_for(job: &str, key: &str) -> bool {
    !matches!(key, "base" | "crates") || job == "test-affected"
}

/// With `--push`, the box gets the working tree without its git history:
/// `test-affected` (alone or in the Helios chain) cannot diff it there, so
/// the client computes the selection and passes it as `crates=`, unless
/// one was given.
pub fn wants_client_selection(req: &Request) -> bool {
    req.push
        && req.param("crates").is_none()
        && (req.job == "test-affected" || matches!(req.chain, Some(Chain::Helios { .. })))
}

/// The requests `--affected` makes of the jobs a selection names: the
/// request's parameters for each, `base=` and `crates=` for
/// `test-affected` alone.
pub fn affected_requests(req: &Request, jobs: &[String]) -> Vec<Request> {
    jobs.iter()
        .map(|job| Request {
            job: job.clone(),
            params: req
                .params
                .iter()
                .filter(|(k, _)| param_for(job, k))
                .cloned()
                .collect(),
            push: req.push,
            ..Request::default()
        })
        .collect()
}

/// The exit code of a series of jobs: the first failure's, else 75 when
/// one could not be served, else 0.
pub fn combined(codes: &[u8]) -> u8 {
    codes
        .iter()
        .copied()
        .find(|c| *c != 0 && *c != EX_TEMPFAIL)
        .or_else(|| codes.iter().copied().find(|c| *c == EX_TEMPFAIL))
        .unwrap_or(0)
}

fn affected(root: &Path, req: &Request) -> Result<u8, String> {
    let base = req
        .param("base")
        .unwrap_or(crate::affected::DEFAULT_BASE)
        .to_string();
    let (selection, files) = crate::affected::compute(root, &base)?;
    eprint!("{}", selection.summary(&base, files));
    let mut req = req.clone();
    if req.param("base").is_none() {
        req.params.push(("base".into(), base));
    }
    if req.push && req.param("crates").is_none() {
        req.params.push(("crates".into(), selection.crates_param()));
    }
    let benchfile = std::fs::read_to_string(root.join("tools/bench/Benchfile")).unwrap_or_default();
    let mut results = Vec::new();
    let mut skipped = Vec::new();
    for mut job in affected_requests(&req, &selection.box_jobs()) {
        // a job that needs a parameter only a person can give (mask-parity's
        // `dt=`) is named, not refused: the rest of the series still runs
        let missing: Vec<String> = required_params(&benchfile, &job.job)
            .into_iter()
            .filter(|p| job.param(p).is_none())
            .collect();
        if !missing.is_empty() {
            println!(
                "\nbench-remote: --affected: {} skipped (needs {})",
                job.job,
                missing.join("=, ") + "="
            );
            skipped.push((job.job, missing));
            continue;
        }
        println!("\nbench-remote: --affected: {}", job.job);
        let code = remote(root, &mut job)?;
        results.push((job.job, code));
    }
    println!("\nbench-remote: --affected results");
    for (job, code) in &results {
        let result = match *code {
            0 => "ok".to_string(),
            EX_TEMPFAIL => "unavailable (75)".to_string(),
            c => format!("exit {c}"),
        };
        println!("  {job:<14} {result}");
    }
    for (job, missing) in &skipped {
        println!(
            "  {job:<14} skipped: run it alone with {}",
            missing
                .iter()
                .map(|m| format!("{m}=…"))
                .collect::<Vec<_>>()
                .join(" ")
        );
    }
    let codes: Vec<u8> = results.iter().map(|(_, c)| *c).collect();
    Ok(combined(&codes))
}

/// `cargo check` runs here instead of on the box when
/// `HELIOS_BENCH_LOCAL_CHECK=1` (the default is the box's `check` job).
fn local_check() -> bool {
    std::env::var_os("HELIOS_BENCH_LOCAL_CHECK").is_some()
}

/// The box's `check` (or `egui-pop-check`) job sent before a job that
/// builds, with the same branch, crate and pushed code; none for the check
/// jobs themselves, for jobs that build nothing, with
/// `HELIOS_BENCH_NO_CHECK=1`, or when the check runs here.
pub fn check_request(req: &Request) -> Option<Request> {
    // the box runs it itself now (the Benchfile's `first`): this is only
    // for a box without `first`, asked with HELIOS_BENCH_CLIENT_CHECK=1
    let wanted = std::env::var_os("HELIOS_BENCH_CLIENT_CHECK").is_some()
        && !local_check()
        && std::env::var_os("HELIOS_BENCH_NO_CHECK").is_none();
    if wanted { check_for(req) } else { None }
}

/// The `check` request for a job that builds (none for the check jobs
/// themselves and for jobs that build nothing).
pub fn check_for(req: &Request) -> Option<Request> {
    let builds_nothing = [
        "check",
        "egui-pop-check",
        "egui-pop-clippy",
        "lint",
        "thumb-bench",
        "release",
    ];
    if req.job.is_empty() || builds_nothing.contains(&req.job.as_str()) {
        return None;
    }
    let egui_pop = req.job.starts_with("egui-pop");
    let keep: &[&str] = if egui_pop {
        &["branch", "egui_pop", "crate", "priority", "src"]
    } else {
        &["branch", "crate", "priority", "src"]
    };
    let mut params: Vec<(String, String)> = req
        .params
        .iter()
        .filter(|(k, _)| keep.contains(&k.as_str()))
        .cloned()
        .collect();
    let name = format!("{}-check", req.param("ext_job_id").unwrap_or(&req.job));
    params.push(("ext_job_id".into(), name));
    Some(Request {
        job: if egui_pop { "egui-pop-check" } else { "check" }.into(),
        params,
        push: false,
        affected: false,
        chain: None,
        expect_fail: false,
    })
}

/// The local checkout of egui-pop that has `branch` checked out (the
/// sibling `../egui-pop` or one of its worktrees), if any.
fn egui_pop_checkout(root: &Path, branch: &str) -> Option<PathBuf> {
    let main = root.parent()?.join("egui-pop");
    let list = git(&main, &["worktree", "list", "--porcelain"])?;
    let mut path: Option<PathBuf> = None;
    for line in list.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            path = Some(PathBuf::from(p));
        } else if line.strip_prefix("branch refs/heads/") == Some(branch) {
            return path;
        }
    }
    None
}

/// The code the box will build compiles here first, tests included: a
/// compile error never reaches the box (owner, 2026-11-08). `cargo check
/// --tests` on the crate a job names, else on the workspace, in the
/// checkout's own target folder.
fn compiles(dir: &Path, krate: Option<&str>) -> Result<(), String> {
    let mut cmd = Command::new("cargo");
    cmd.args(["check", "--locked", "--offline", "--tests", "--quiet"])
        .current_dir(dir)
        .env_remove("CARGO_TARGET_DIR")
        .env("CARGO_INCREMENTAL", "0")
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    match krate {
        Some(k) => cmd.args(["-p", k]),
        None => cmd.arg("--workspace"),
    };
    eprintln!(
        "bench-remote: pre-flight: cargo check --tests {} in {}",
        krate.map_or("--workspace".to_string(), |k| format!("-p {k}")),
        dir.display()
    );
    let out = cmd.output().map_err(|e| format!("cargo check: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    let first: Vec<&str> = err
        .lines()
        .filter(|l| l.starts_with("error"))
        .take(4)
        .collect();
    Err(format!(
        "it does not compile here ({}): fix it before queueing",
        first.join(" | ")
    ))
}

/// The exit code of a run refused before it was queued (`EX_DATAERR`).
const EX_PREFLIGHT: u8 = 65;

/// Checks a few seconds settle here, before a job waits in the queue and
/// fails on the box: the branch is on origin (and is this checkout's HEAD
/// when it is the current branch), and, when the box runs this checkout's
/// code, Cargo.lock is up to date and the changelog fragments are well
/// formed (the release job refuses them otherwise).
fn preflight(
    root: &Path,
    job: &str,
    given: &[(String, String)],
    branch: &str,
    push: bool,
) -> Result<(), String> {
    if let Ok(benchfile) = std::fs::read_to_string(root.join("tools/bench/Benchfile")) {
        let missing: Vec<String> = required_params(&benchfile, job)
            .into_iter()
            .filter(|p| !given.iter().any(|(k, _)| k == p))
            .collect();
        if !missing.is_empty() {
            return Err(format!(
                "job `{job}` needs {} (the box would refuse it)",
                missing
                    .iter()
                    .map(|m| format!("`{m}=`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    let current = git(root, &["rev-parse", "--abbrev-ref", "HEAD"]);
    // egui-pop's jobs build egui-pop's branch: Helios's checkout is not what they test
    let here = !job.starts_with("egui-pop") && (push || current.as_deref() == Some(branch));
    if !push && !branch.is_empty() {
        let remote = git(
            root,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/remotes/origin/{branch}"),
            ],
        )
        .ok_or_else(|| {
            format!("origin has no branch `{branch}` here: push it first (or --push)")
        })?;
        let unpushed = git(root, &["rev-list", "--count", &format!("{remote}..HEAD")]);
        if here && unpushed.as_deref().is_some_and(|n| n != "0") {
            return Err(format!(
                "this checkout has {} commit(s) origin/{branch} lacks: push the branch first (or --push)",
                unpushed.unwrap_or_default()
            ));
        }
    }
    if job.starts_with("egui-pop")
        && let Some(branch) = given
            .iter()
            .find(|(k, _)| k == "egui_pop")
            .map(|(_, v)| v.as_str())
        && local_check()
        && let Some(dir) = egui_pop_checkout(root, branch)
    {
        compiles(
            &dir,
            given
                .iter()
                .find(|(k, _)| k == "crate")
                .map(|(_, v)| v.as_str()),
        )?;
    }
    if !here {
        return Ok(());
    }
    let lock = Command::new("cargo")
        .args(["metadata", "--locked", "--offline", "--format-version", "1"])
        .current_dir(root)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("cargo metadata: {e}"))?;
    if !lock.status.success() {
        let why = String::from_utf8_lossy(&lock.stderr);
        if why.contains("lock file") {
            return Err(
                "Cargo.lock is out of date: run `cargo update -w --offline` and commit it".into(),
            );
        }
    }
    if local_check() {
        compiles(
            root,
            given
                .iter()
                .find(|(k, _)| k == "crate")
                .map(|(_, v)| v.as_str()),
        )?;
    }
    crate::read_fragments(&root.join("changelog.d"))
        .map_err(|problems| format!("changelog fragments: {}", problems.join("; ")))?;
    Ok(())
}

/// `branch=` when none is given: the current branch, refused when it is
/// `main` (see `branch_for`). With `--push`, the
/// branch is also put on origin when only this checkout has it.
fn set_branch(root: &Path, req: &mut Request) -> Result<(), String> {
    if req.param("branch").is_none() {
        let branch = branch_for(current_branch(root).as_deref(), req.push)?;
        req.params.insert(0, ("branch".into(), branch));
    }
    if req.push {
        ensure_on_origin(root, req.param("branch").unwrap_or_default())?;
    }
    Ok(())
}

/// Before submitting: the working tree pushed with `--push` (`src=`), else
/// a warning when the box will not see what is here. `Some(75)` when the
/// push failed.
fn prepare(root: &Path, b: &Bench, req: &mut Request) -> Option<u8> {
    let branch = req.param("branch").unwrap_or_default().to_string();
    if std::env::var_os("HELIOS_BENCH_NO_PREFLIGHT").is_none()
        && let Err(why) = preflight(root, &req.job, &req.params, &branch, req.push)
    {
        eprintln!(
            "bench-remote: not queued: {why}\n\
             bench-remote: (HELIOS_BENCH_NO_PREFLIGHT=1 queues it anyway)"
        );
        return Some(EX_PREFLIGHT);
    }
    if wants_client_selection(req) {
        let base = req
            .param("base")
            .unwrap_or(crate::affected::DEFAULT_BASE)
            .to_string();
        match crate::affected::compute(root, &base) {
            Ok((selection, files)) => {
                eprint!("{}", selection.summary(&base, files));
                req.params.push(("crates".into(), selection.crates_param()));
            }
            Err(e) => {
                eprintln!("bench-remote: not queued: the affected crates: {e}");
                return Some(EX_PREFLIGHT);
            }
        }
    }
    if let Some(name) = pushed_src(req, root, &submit_token()) {
        if let Err(e) = push(b, root, &name, false) {
            return Some(unavailable(&e));
        }
        req.params.push(("src".into(), name));
    } else {
        warn_unpushed(root, &branch);
    }
    None
}

fn remote(root: &Path, req: &mut Request) -> Result<u8, String> {
    drop_foreign_push(req);
    let b = Bench::configure(root)?;
    if let Err(why) = check_box(&b) {
        return Ok(unavailable(&why));
    }
    set_branch(root, req)?;
    if req.param("ext_job_id").is_none() {
        let name = default_ext_job_id(&req.job, &req.params);
        eprintln!("bench-remote: ext_job_id={name} (a new run under this name replaces this one)");
        req.params.push(("ext_job_id".into(), name));
    }
    if req.param("priority").is_none()
        && let Some(p) = default_priority(&req.job)
    {
        req.params.push(("priority".into(), p.into()));
    }
    if let Some(code) = prepare(root, &b, req) {
        return Ok(code);
    }
    if let Some(mut check) = check_request(req) {
        eprintln!(
            "bench-remote: first `{}` on the box: a compile error stops there",
            check.job
        );
        let code = remote(root, &mut check)?;
        if code != 0 {
            eprintln!(
                "bench-remote: `{}` not queued: the code does not compile",
                req.job
            );
            return Ok(code);
        }
    }

    let started = Instant::now();
    let mut words: Vec<String> = vec!["run".into(), req.job.clone()];
    words.extend(req.params.iter().map(|(k, v)| format!("{k}={v}")));
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    // the queue display starts once the box names the job, and stops with it
    let stop = Arc::new(AtomicBool::new(false));
    let watching = {
        let (b, stop) = (b.clone(), Arc::clone(&stop));
        let started = AtomicBool::new(false);
        let job = req.job.clone();
        let hook: OnLine = Arc::new(move |line: &str| {
            if let Some(id) = submit_line_id(line, &job)
                && !started.swap(true, Ordering::Relaxed)
            {
                watch_queue(b.clone(), id.to_string(), Arc::clone(&stop));
            }
        });
        hook
    };
    let (code, lines) = follow(b.ssh(10, &words).stdin(Stdio::null()), &watching);
    // with a Benchfile `first`, the prerequisite is queued first: the job
    // followed is the one its own submit line names, by id
    let Some(id) = submitted_id(&lines, &req.job).map(str::to_string) else {
        stop.store(true, Ordering::Relaxed);
        remove_pushed(&b, root, req);
        return Ok(refused(&b, code, &lines));
    };
    let Some(code) = finish(&b, root, req, &id, started, (code, lines), &stop) else {
        return Ok(EX_TEMPFAIL);
    };
    remove_pushed(&b, root, req);
    Ok(code)
}

/// Removes the tree this run pushed (its `src=`), once its job has ended.
fn remove_pushed(b: &Bench, root: &Path, req: &Request) {
    if req.push
        && let Some(name) = req.param("src")
    {
        let _ = push(b, root, name, true);
    }
}

/// The exit code of a submission the box did not queue.
fn refused(b: &Bench, code: Option<i32>, lines: &[String]) -> u8 {
    match classify(code) {
        Outcome::Unavailable => unavailable(&unavailable_reason(lines)),
        Outcome::Lost => unavailable(&format!("unreachable ({})", b.destination)),
        // refused (above the envelope, unknown job...): the box said why
        Outcome::Exit(c) => c.max(1),
    }
}

/// Follows a queued job to its end from what the command following it left
/// (`followed`: its exit code and lines): reattaches (`wait <id>`) on a
/// dropped connection, then fetches the results and prints the summary;
/// the job's exit code. `None` when the connection could not be
/// reattached: the job may still run, and the reason is printed.
fn finish(
    b: &Bench,
    root: &Path,
    req: &Request,
    id: &str,
    started: Instant,
    followed: (Option<i32>, Vec<String>),
    stop: &AtomicBool,
) -> Option<u8> {
    let (mut code, mut lines) = followed;
    let quiet: OnLine = Arc::new(|_: &str| {});
    let mut attempts = 0;
    // the result is the box's word on this id (`status <id>`): a follower
    // that printed another job's log and exit is never taken for it
    let exit = loop {
        if classify(code) == Outcome::Lost {
            eprintln!("bench-remote: lost the connection to job {id}");
        } else {
            let status = query_json(b, &format!("status {id} --json"));
            match job_verdict(id, status.as_ref(), &lines, code) {
                Verdict::Ended(outcome) => break Some(outcome),
                Verdict::Pending => {
                    eprintln!("bench-remote: the box says job {id} has not ended");
                }
            }
        }
        if attempts >= REATTACH {
            break None;
        }
        attempts += 1;
        eprintln!("bench-remote: following job {id} again ({attempts}/{REATTACH})");
        std::thread::sleep(REATTACH_PAUSE);
        let (c, more) = follow(b.ssh(10, &["wait", id]).stdin(Stdio::null()), &quiet);
        code = c;
        lines.extend(more);
    };
    stop.store(true, Ordering::Relaxed);
    let Some(exit) = exit else {
        unavailable(&format!(
            "lost job {id}; it may still run: reattach later with `wait {id}`"
        ));
        return None;
    };
    let took = started.elapsed();
    let dir = match fetch(b, root, id) {
        Ok(dir) => Some(dir),
        Err(e) => {
            eprintln!("bench-remote: {e}");
            None
        }
    };
    Some(match exit {
        Outcome::Unavailable => {
            summary(req, id, EX_TEMPFAIL, took, dir.as_deref());
            unavailable(&unavailable_reason(&lines))
        }
        Outcome::Exit(c) => {
            summary(req, id, c, took, dir.as_deref());
            if c != 0 {
                let mut all = lines.clone();
                if let Some(d) = dir.as_deref()
                    && let Ok(log) = std::fs::read_to_string(d.join("log"))
                {
                    all.extend(log.lines().map(str::to_string));
                }
                record_failure(req, id, c, &all, req.expect_fail);
                if c == EX_DEPENDENCY {
                    record_prerequisites(b, root, req, &all);
                }
            }
            c
        }
        Outcome::Lost => {
            summary(req, id, EX_TEMPFAIL, took, dir.as_deref());
            unavailable(&format!("the connection to job {id} was lost"))
        }
    })
}

/// A step of a chain: its name in the chain, its job as a request (its
/// parameters, `ext_job_id=` included), the steps it waits for.
#[derive(Debug, PartialEq, Eq)]
pub struct Step {
    pub name: &'static str,
    pub req: Request,
    pub after_ok: Vec<&'static str>,
}

/// A chain's steps from the request's parameters (`branch=` already set):
/// each step gets them all but `base=`, kept for `test-affected`, and
/// `priority=`, which only the first step carries (`high` by default for
/// egui-pop's chain; the steps after it are bumped as their turn comes).
/// Each step is named on the box by its default `ext_job_id`, so a step
/// submitted again alone replaces it in the chain.
pub fn chain_steps(chain: Chain, req: &Request) -> Vec<Step> {
    let plan: Vec<(&'static str, &str, Vec<&'static str>)> = match chain {
        Chain::EguiPop => vec![
            ("catalogues", "egui-pop-catalogues", vec![]),
            ("snapshots", "egui-pop-snapshots", vec!["catalogues"]),
            ("gate", "egui-pop-gate", vec!["snapshots"]),
        ],
        Chain::Helios { release } => {
            let mut steps = vec![("lint", "lint", vec![]), ("test", "test-affected", vec![])];
            if release {
                steps.push(("release", "release", vec!["lint", "test"]));
            }
            steps
        }
    };
    let high = match req.param("priority") {
        Some(p) => p == "high",
        None => chain == Chain::EguiPop,
    };
    plan.into_iter()
        .enumerate()
        .map(|(n, (name, job, after_ok))| {
            let mut params: Vec<(String, String)> = req
                .params
                .iter()
                .filter(|(k, _)| k != "priority" && param_for(job, k))
                .cloned()
                .collect();
            if high && n == 0 {
                params.push(("priority".into(), "high".into()));
            }
            params.push(("ext_job_id".into(), default_ext_job_id(job, &params)));
            Step {
                name,
                req: Request {
                    job: job.into(),
                    params,
                    push: req.push,
                    ..Request::default()
                },
                after_ok,
            }
        })
        .collect()
}

/// The steps as `chain` reads them on its stdin: one
/// `name = job [key=value...] [after_ok=name,...]` per line.
pub fn chain_text(steps: &[Step]) -> String {
    steps
        .iter()
        .map(|s| {
            let mut line = format!("{} = {}", s.name, s.req.job);
            for (k, v) in &s.req.params {
                let _ = write!(line, " {k}={v}");
            }
            if !s.after_ok.is_empty() {
                let _ = write!(line, " after_ok={}", s.after_ok.join(","));
            }
            line + "\n"
        })
        .collect()
}

/// The ids the box gave a chain's steps, from its line
/// `mcu-job: chain: <name>=<id> ...`.
pub fn chain_ids(lines: &[String]) -> Option<Vec<(String, String)>> {
    let line = lines
        .iter()
        .rev()
        .find_map(|l| job_line(l)?.strip_prefix("chain: "))?;
    line.split_whitespace()
        .map(|w| {
            let (name, id) = w.split_once('=')?;
            valid_id(id).then(|| (name.to_string(), id.to_string()))
        })
        .collect()
}

/// A step's result in the chain's table.
fn step_result(code: u8) -> String {
    match code {
        0 => "ok".into(),
        EX_TEMPFAIL => "unavailable (75)".into(),
        EX_DEPENDENCY => "skipped: a step before failed (79)".into(),
        c => format!("exit {c}"),
    }
}

/// The exit code of a job whose `after_ok` dependency did not succeed.
pub const EX_DEPENDENCY: u8 = 79;

/// Runs a box command with `input` on its stdin, its output streamed to
/// ours and kept.
fn with_input(cmd: &mut Command, input: &str) -> (Option<i32>, Vec<String>) {
    let mut child = match cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => return (Some(255), vec![format!("cannot run ssh: {e}")]),
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input.as_bytes());
    }
    let Ok(out) = child.wait_with_output() else {
        return (None, Vec::new());
    };
    let (stdout, stderr) = (
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    print!("{stdout}");
    eprint!("{stderr}");
    let lines = stdout.lines().chain(stderr.lines()).map(String::from);
    (out.status.code(), lines.collect())
}

/// `--chain`: the chain's steps submitted at once (`chain --detach`), then
/// each followed in turn like a single job (its log, results and summary),
/// and a table of their results. The exit code is the first failure's (79
/// for a step skipped because one before it failed), else 75 when a step
/// could not be served, else 0.
fn chain(root: &Path, req: &mut Request, kind: Chain) -> Result<u8, String> {
    drop_foreign_push(req);
    let b = Bench::configure(root)?;
    if let Err(why) = check_box(&b) {
        return Ok(unavailable(&why));
    }
    set_branch(root, req)?;
    if let Some(code) = prepare(root, &b, req) {
        return Ok(code);
    }
    let steps = chain_steps(kind, req);
    for s in &steps {
        eprintln!(
            "bench-remote: --chain: {} = {} ext_job_id={}",
            s.name,
            s.req.job,
            s.req.param("ext_job_id").unwrap_or_default()
        );
    }
    let (code, lines) = with_input(&mut b.ssh(10, &["chain", "--detach"]), &chain_text(&steps));
    let ids = chain_ids(&lines).filter(|ids| {
        steps
            .iter()
            .all(|s| ids.iter().any(|(name, _)| name == s.name))
    });
    let Some(ids) = ids else {
        remove_pushed(&b, root, req);
        return Ok(refused(&b, code, &lines));
    };
    let high = steps[0].req.param("priority") == Some("high");
    let mut results: Vec<(&Step, &str, Option<u8>)> = Vec::new();
    let mut lost = false;
    for (n, step) in steps.iter().enumerate() {
        let id = ids
            .iter()
            .find(|(name, _)| name == step.name)
            .map_or("", |(_, id)| id.as_str());
        if lost {
            results.push((step, id, None));
            continue;
        }
        println!("\nbench-remote: --chain: {} ({})", step.name, step.req.job);
        if high && n > 0 {
            bump(&b, id);
        }
        let started = Instant::now();
        let stop = Arc::new(AtomicBool::new(false));
        watch_queue(b.clone(), id.to_string(), Arc::clone(&stop));
        let quiet: OnLine = Arc::new(|_: &str| {});
        let followed = follow(b.ssh(10, &["wait", id]).stdin(Stdio::null()), &quiet);
        let code = finish(&b, root, &step.req, id, started, followed, &stop);
        lost = code.is_none();
        results.push((step, id, code));
    }
    if !lost {
        remove_pushed(&b, root, req);
    }
    println!("\nbench-remote: --chain results");
    for (step, id, code) in &results {
        let result = code.map_or_else(
            || format!("not followed: reattach with `wait {id}`"),
            step_result,
        );
        println!("  {:<11} {:<20} {id:<22} {result}", step.name, step.req.job);
    }
    let codes: Vec<u8> = results
        .iter()
        .map(|(_, _, c)| c.unwrap_or(EX_TEMPFAIL))
        .collect();
    Ok(combined(&codes))
}

/// Gives a step of a high-priority chain the project's high priority once
/// its turn comes (the box keeps one per project). A step already ended,
/// or a box that refuses, changes nothing.
fn bump(b: &Bench, id: &str) {
    let Ok(out) = b
        .ssh(5, &["bump", id])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return;
    };
    if out.status.success() {
        print!("{}", String::from_utf8_lossy(&out.stdout));
    }
}

/// How often the queue is read while a job waits.
const QUEUE_POLL: Duration = Duration::from_mins(1);

/// How many unusable answers in a row end the queue display.
const QUEUE_TRIES: u32 = 3;

/// A box command's JSON answer; `None` when it fails or is not JSON. Text
/// before the JSON (`box` prints its state line first) is skipped.
fn query_json(b: &Bench, command: &str) -> Option<Value> {
    let out = b
        .ssh(5, &[command])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_json(&String::from_utf8_lossy(&out.stdout))
}

fn parse_json(text: &str) -> Option<Value> {
    serde_json::from_str(&text[text.find('{')?..]).ok()
}

/// Bytes as the box shows them: GiB, one decimal.
fn gb(bytes: f64) -> String {
    format!("{:.1} GB", bytes / f64::from(1u32 << 30))
}

/// A job's threads: a count, or the list of the threads it holds.
fn threads_of(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_array().map(|a| a.len() as u64))
}

/// The job's entry in `health`, and whether it runs (else it waits).
fn job_entry<'a>(health: &'a Value, id: &str) -> Option<(&'a Value, bool)> {
    let queue = health.get("queue")?;
    let find = |list: &str| {
        queue
            .get(list)?
            .as_array()?
            .iter()
            .find(|j| j.get("id").and_then(Value::as_str) == Some(id))
    };
    find("waiting")
        .map(|j| (j, false))
        .or_else(|| find("running").map(|j| (j, true)))
}

/// The line printed once a job has its id, from `health`: the box's
/// capacity, what running jobs hold, and what this job asks for. `None`
/// when a field is missing.
pub fn capacity_line(health: &Value, id: &str) -> Option<String> {
    let queue = health.get("queue")?;
    let cap = queue.get("capacity")?;
    let threads = cap.get("threads")?.as_u64()?;
    let memory = cap.get("memory")?.as_f64()?;
    let running = queue.get("running")?.as_array()?;
    let waiting = queue.get("waiting")?.as_array()?;
    let mut used_threads = 0;
    let mut used_memory = 0.0;
    for j in running {
        used_threads += threads_of(j.get("threads")?)?;
        used_memory += j.get("memory")?.as_f64()?;
    }
    let (job, is_running) = job_entry(health, id)?;
    let job_threads = threads_of(job.get(if is_running { "threads" } else { "cores" })?)?;
    let job_memory = job.get("memory")?.as_f64()?;
    Some(format!(
        "box: {threads} threads, {} for jobs; in use {used_threads} threads, {} \
         ({} running, {} waiting); this job {job_threads} threads, {}",
        gb(memory),
        gb(used_memory),
        running.len(),
        waiting.len(),
        gb(job_memory)
    ))
}

/// Where a job stands in `health`.
#[derive(Debug, PartialEq)]
pub enum Place {
    Waiting(Waiting),
    /// Running, or no longer in the queue (done, cancelled).
    Started,
}

/// A waiting job's place in the queue.
#[derive(Debug, PartialEq)]
pub struct Waiting {
    pub position: u64,
    /// The waiting jobs ahead of it, as `project/job`.
    pub ahead: Vec<String>,
    /// Why it waits, as the box says it.
    pub why: String,
    /// When it should start (Unix seconds); `None` when the box cannot say.
    pub eta_start: Option<u64>,
}

impl Waiting {
    /// What a change is judged on: the start estimate to the minute.
    fn key(&self) -> (u64, &[String], &str, Option<u64>) {
        (
            self.position,
            &self.ahead,
            &self.why,
            self.eta_start.map(|t| t / 60),
        )
    }
}

/// The job's place in `health`; `None` when a field is missing.
pub fn job_place(health: &Value, id: &str) -> Option<Place> {
    let Some((job, running)) = job_entry(health, id) else {
        // the queue must be readable to tell "gone" from "unreadable"
        health.pointer("/queue/waiting")?.as_array()?;
        health.pointer("/queue/running")?.as_array()?;
        return Some(Place::Started);
    };
    if running {
        return Some(Place::Started);
    }
    let ahead = job
        .get("ahead")?
        .as_array()?
        .iter()
        .map(|a| {
            let project = a.get("project")?.as_str()?;
            let job = a.get("job")?.as_str()?;
            Some(format!("{project}/{job}"))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Place::Waiting(Waiting {
        position: job.get("position")?.as_u64()?,
        ahead,
        why: job.get("waiting")?.as_str()?.to_string(),
        eta_start: job
            .get("eta_start")
            .and_then(Value::as_f64)
            .map(|t| t.max(0.0) as u64),
    }))
}

/// A waiting job's line, its start estimate relative to `now` (Unix seconds).
pub fn waiting_line(w: &Waiting, now: u64) -> String {
    let ahead = match w.ahead.len() {
        0 => "none ahead".to_string(),
        n => format!("{n} ahead ({})", w.ahead.join(", ")),
    };
    let start = match w.eta_start {
        None => "start unknown".to_string(),
        Some(t) if t <= now + 60 => "start within a minute".to_string(),
        Some(t) => format!("start in ~{} min", (t - now).div_ceil(60)),
    };
    format!(
        "queued: position {}, {ahead}; {}; {start}",
        w.position, w.why
    )
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Shows the box's capacity once, then the job's place while it waits, in
/// the background; it ends when the job starts, when `stop` is set, or
/// after a few unusable answers. It never fails the run.
fn watch_queue(b: Bench, id: String, stop: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        let mut shown_capacity = false;
        let mut last: Option<Waiting> = None;
        let mut misses = 0;
        loop {
            let health = query_json(&b, "health");
            if stop.load(Ordering::Relaxed) {
                return;
            }
            if let (Some(h), false) = (&health, shown_capacity) {
                shown_capacity = true;
                if let Some(line) = capacity_line(h, &id) {
                    eprintln!("bench-remote: {line}");
                }
            }
            match health.as_ref().and_then(|h| job_place(h, &id)) {
                Some(Place::Started) => return,
                Some(Place::Waiting(w)) => {
                    misses = 0;
                    if last.as_ref().map(Waiting::key) != Some(w.key()) {
                        eprintln!("bench-remote: {}", waiting_line(&w, unix_now()));
                        last = Some(w);
                    }
                }
                None => {
                    misses += 1;
                    if misses >= QUEUE_TRIES {
                        return;
                    }
                }
            }
            let until = Instant::now() + QUEUE_POLL;
            while Instant::now() < until {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    });
}

/// `bench-remote queue`: the box's `queue`, as it prints it.
/// `cancel <ext_job_id>`: the box's job id for one job by its name,
/// `x:<name>`, the name made acceptable to the box as `ext_job_id=` is (an
/// `x:` already there is kept once). One name, nothing else.
pub fn parse_cancel(args: &[&str]) -> Option<String> {
    let [name] = args else { return None };
    let name = name.strip_prefix("x:").unwrap_or(name);
    if name.is_empty() || name.starts_with('-') {
        return None;
    }
    let name = clean_ext_job_id(name);
    (!name.is_empty()).then(|| format!("x:{name}"))
}

/// `cancel x:<name>` on the box: the job stops, queued or running; its log
/// and `out/` are kept. For one's own jobs only (docs/bench.md, "Rules for
/// agents").
fn cancel(root: &Path, id: &str) -> Result<u8, String> {
    let b = Bench::configure(root)?;
    let status = b
        .ssh(5, &["cancel", id])
        .stdin(Stdio::null())
        .status()
        .map_err(|e| format!("cannot run ssh: {e}"))?;
    Ok(match classify(status.code()) {
        Outcome::Exit(c) => c,
        Outcome::Unavailable => EX_TEMPFAIL,
        Outcome::Lost => unavailable(&format!("unreachable ({})", b.destination)),
    })
}

fn queue(root: &Path) -> Result<u8, String> {
    let b = Bench::configure(root)?;
    let status = b
        .ssh(5, &["queue"])
        .stdin(Stdio::null())
        .status()
        .map_err(|e| format!("cannot run ssh: {e}"))?;
    Ok(match classify(status.code()) {
        Outcome::Exit(c) => c,
        Outcome::Unavailable => EX_TEMPFAIL,
        Outcome::Lost => unavailable(&format!("unreachable ({})", b.destination)),
    })
}

/// A warning when a linked worktree builds into a folder outside it.
/// Cargo names a workspace crate's artifacts after its path inside the
/// workspace, so two worktrees of one repository sharing a folder overwrite
/// each other's builds and read stale ones as fresh (docs/bench.md, "The
/// development machine"). `linked` is whether `root` is a linked worktree.
fn shared_target_warning(linked: bool, target: Option<&Path>, root: &Path) -> Option<String> {
    match target {
        Some(dir) if linked && !dir.starts_with(root) => Some(format!(
            "CARGO_TARGET_DIR ({}) is outside this worktree; worktrees of one \
             repository overwrite each other's builds there. Unset it so the \
             worktree builds into its own target/ (docs/bench.md, \"The \
             development machine\")",
            dir.display()
        )),
        _ => None,
    }
}

// ---------------------------------------------------------------- failures

/// Every failed box job, with the reason the agent that queued it gives:
/// one JSON line per job in `$XDG_STATE_HOME/helios-bench/failures.jsonl`,
/// shared by every worktree. `bench-remote why <id> <reason>` records the
/// reason; `bench-remote failures` lists the jobs still unexplained.
fn failures_file() -> PathBuf {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .unwrap_or_else(|| PathBuf::from("."));
    state.join("helios-bench").join("failures.jsonl")
}

/// What kind of failure an exit code is, as the box reports it.
pub fn failure_class(code: u8) -> &'static str {
    match code {
        2 => "refused by the box (a parameter missing or invalid)",
        3 => "checkout or setup failed",
        100 | 101 => "tests failed",
        124 => "timed out",
        130 => "cancelled",
        EX_TEMPFAIL => "box unavailable",
        EX_PREFLIGHT => "refused by the pre-flight",
        _ => "the job's command failed",
    }
}

/// The lines of a job's output that say what failed: failing tests,
/// errors, refusals, panics (at most eight).
pub fn failure_lines(lines: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for l in lines {
        let t = l.trim();
        let hit = t.starts_with("FAIL [")
            || t.starts_with("TIMEOUT [")
            || t.starts_with("error:")
            || t.starts_with("error[")
            || t.contains("refused")
            || t.contains("panicked at")
            || t.starts_with("bench: checkout");
        if hit && !out.iter().any(|o| o == t) {
            out.push(t.to_string());
        }
        if out.len() == 8 {
            break;
        }
    }
    out
}

fn read_failures_in(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// Every failed box job recorded on this machine (`failures.jsonl`).
pub fn read_failures() -> Vec<Value> {
    read_failures_in(&failures_file())
}

fn write_failures_in(path: &Path, all: &[Value]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let text = all.iter().fold(String::new(), |mut t, v| {
        let _ = writeln!(t, "{v}");
        t
    });
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

/// A failed job's line in the failures file.
pub fn failure_entry(
    id: &str,
    job: &str,
    params: &[(String, String)],
    code: u8,
    lines: &[String],
    expected: bool,
) -> Value {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let params: serde_json::Map<String, Value> = params
        .iter()
        .map(|(k, v)| (k.clone(), Value::from(v.clone())))
        .collect();
    serde_json::json!({
        "id": id,
        "at": now,
        "job": job,
        "params": params,
        "exit": code,
        "class": failure_class(code),
        "errors": failure_lines(lines),
        "reason": if expected { Value::from("expected: a reproduction before the fix (expect=fail)") } else { Value::Null },
    })
}

/// Adds (or replaces) a job's line in the failures file.
fn store_failure(path: &Path, entry: Value) -> Result<(), String> {
    let mut all = read_failures_in(path);
    all.retain(|v| v["id"] != entry["id"]);
    all.push(entry);
    write_failures_in(path, &all)
}

/// Records a failed job; an expected one (`expect=fail`) carries its reason.
fn record_failure(req: &Request, id: &str, code: u8, lines: &[String], expected: bool) {
    let entry = failure_entry(id, &req.job, &req.params, code, lines, expected);
    if let Err(e) = store_failure(&failures_file(), entry) {
        eprintln!("bench-remote: could not record the failure: {e}");
        return;
    }
    if !expected {
        eprintln!(
            "bench-remote: job {id} failed ({}). Record why, in one line: \
             cargo xtask bench-remote why {id} \"<cause, and what you do about it>\"",
            failure_class(code)
        );
    }
}

/// A failed `first` prerequisite the box names in a job's output:
/// `bench: first: check <id> failed (exit 1): not run (exit 79)` in its
/// log, or `first: check <id> exit 1` in `status <id>`; its job, id and
/// exit code.
pub fn failed_first(line: &str) -> Option<(&str, &str, u8)> {
    let t = line.trim();
    let t = job_line(t).unwrap_or(t);
    let t = t.strip_prefix("bench: ").unwrap_or(t);
    let mut words = t.strip_prefix("first: ")?.split_whitespace();
    let job = words.next()?;
    let id = words.next()?;
    let code = match words.next()? {
        // `failed (exit 1): ...`
        "failed" if words.next()? == "(exit" => words.next()?,
        "exit" => words.next()?,
        _ => return None,
    };
    let code: u8 = code.trim_end_matches([')', ':']).parse().ok()?;
    (valid_id(id) && code != 0).then_some((job, id, code))
}

/// The exit code of a job that ended in failure, from the box's
/// `status <id> --json` (`"state": "exit 1"`); `None` while it waits or
/// runs, or when it succeeded.
pub fn status_failure(status: &Value) -> Option<u8> {
    let code: u8 = status["state"]
        .as_str()?
        .strip_prefix("exit ")?
        .trim()
        .parse()
        .ok()?;
    (code != 0).then_some(code)
}

/// A job's name and parameters, from the `request` file of its results.
pub fn request_of(text: &str) -> Option<(String, Vec<(String, String)>)> {
    let v: Value = serde_json::from_str(text).ok()?;
    let job = v["name"].as_str()?.to_string();
    let params = v["params"]
        .as_object()
        .map(|m| {
            m.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
                .collect()
        })
        .unwrap_or_default();
    Some((job, params))
}

/// A failed job the client did not follow (a `first` prerequisite), as a
/// failures-file line: its request and log fetched from the box when it
/// can, else `job` and `params` as given.
fn box_failure(
    b: &Bench,
    root: &Path,
    id: &str,
    job: &str,
    params: &[(String, String)],
    code: u8,
) -> Value {
    let dir = fetch(b, root, id).ok();
    let read = |name: &str| {
        dir.as_ref()
            .and_then(|d| std::fs::read_to_string(d.join(name)).ok())
    };
    let (job, params) = read("request")
        .and_then(|t| request_of(&t))
        .unwrap_or_else(|| (job.to_string(), params.to_vec()));
    let lines: Vec<String> = read("log")
        .map(|l| l.lines().map(str::to_string).collect())
        .unwrap_or_default();
    failure_entry(id, &job, &params, code, &lines, false)
}

/// After a job ended with 79 (a step before it failed), records the failed
/// `first` prerequisites its output names, which no client followed.
fn record_prerequisites(b: &Bench, root: &Path, req: &Request, lines: &[String]) {
    let mut seen: Vec<&str> = Vec::new();
    for (job, id, code) in lines.iter().filter_map(|l| failed_first(l)) {
        if seen.contains(&id) {
            continue;
        }
        seen.push(id);
        let branch: Vec<(String, String)> = req
            .params
            .iter()
            .filter(|(k, _)| k == "branch")
            .cloned()
            .collect();
        let entry = box_failure(b, root, id, job, &branch, code);
        if let Err(e) = store_failure(&failures_file(), entry) {
            eprintln!("bench-remote: could not record the failure: {e}");
            continue;
        }
        eprintln!(
            "bench-remote: its prerequisite {job} (job {id}) failed ({}). Record why: \
             cargo xtask bench-remote why {id} \"<cause, and what you do about it>\"",
            failure_class(code)
        );
    }
}

/// `why <id> <reason...>`: the reason a failed job failed. A job missing
/// from the failures file (one no client followed) is asked of the box,
/// and added when it really failed.
fn why(root: &Path, id: &str, reason: &str) -> Result<u8, String> {
    why_in(&failures_file(), id, reason, |id| {
        let b = Bench::configure(root).ok()?;
        let out = b
            .ssh(10, &["status", id, "--json"])
            .stdin(Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())?;
        let failed = status_failure(&parse_json(&String::from_utf8_lossy(&out.stdout))?)?;
        Some(box_failure(&b, root, id, "(unknown)", &[], failed))
    })
}

/// `why` on a given failures file; `ask_box` gives the line of a failed job
/// the file does not hold, `None` when the box knows of no such failure.
fn why_in(
    path: &Path,
    id: &str,
    reason: &str,
    ask_box: impl FnOnce(&str) -> Option<Value>,
) -> Result<u8, String> {
    let mut all = read_failures_in(path);
    if !all.iter().any(|v| v["id"] == id) {
        let entry = ask_box(id)
            .ok_or_else(|| format!("no failed job {id} in {}, nor on the box", path.display()))?;
        all.push(entry);
    }
    let entry = all.iter_mut().find(|v| v["id"] == id).expect("present");
    entry["reason"] = Value::from(reason);
    write_failures_in(path, &all)?;
    Ok(0)
}

/// `failures [--all]`: the failed jobs with no reason yet (all with `--all`).
fn failures(all_of_them: bool) -> u8 {
    let all = read_failures();
    let shown: Vec<&Value> = all
        .iter()
        .filter(|v| all_of_them || v["reason"].is_null())
        .collect();
    for v in &shown {
        let params = v["params"]
            .as_object()
            .map(|m| {
                m.iter()
                    .filter(|(k, _)| *k != "ext_job_id" && *k != "priority")
                    .map(|(k, v)| format!("{k}={}", v.as_str().unwrap_or("")))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();
        println!(
            "{}  exit {}  {} {}  [{}]",
            v["id"].as_str().unwrap_or(""),
            v["exit"],
            v["job"].as_str().unwrap_or(""),
            params,
            v["class"].as_str().unwrap_or("")
        );
        for e in v["errors"].as_array().into_iter().flatten().take(3) {
            println!("    {}", e.as_str().unwrap_or(""));
        }
        match v["reason"].as_str() {
            Some(r) => println!("    why: {r}"),
            None => println!("    why: (unexplained)"),
        }
    }
    u8::from(!all_of_them && !shown.is_empty())
}

/// The parameters a job's command needs with no default (`${name}`, not
/// `${name:-…}`, `${name:+…}` or a shell form), read from the Benchfile; `branch` and the box's own
/// (`src`) are left out.
pub fn required_params(benchfile: &str, job: &str) -> Vec<String> {
    let head = format!("[jobs.{job}]");
    let Some(start) = benchfile.find(&head) else {
        return Vec::new();
    };
    let rest = &benchfile[start + head.len()..];
    let section = &rest[..rest.find("\n[").unwrap_or(rest.len())];
    let Some(cmd) = section.find("command = \"\"\"") else {
        return Vec::new();
    };
    let body = &section[cmd + 13..];
    let body = &body[..body.find("\"\"\"").unwrap_or(body.len())];
    let mut out = Vec::new();
    let mut s = body;
    while let Some(i) = s.find("${") {
        s = &s[i + 2..];
        let name: String = s
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        // only `${name}` is required: `${name:-…}` and `${name:+…}` have a
        // default, and any other form (`${f//@/::}`) is the shell's own
        let after = &s[name.len()..];
        let defaulted = !after.starts_with('}');
        // what `${name:+…}` / `${name:-…}` hold only expands when the
        // parameter is set (or stands in when it is not): a `${test}` inside
        // `${test:+--test ${test}}` is no requirement, so skip the whole form
        if after.starts_with(":+") || after.starts_with(":-") {
            let mut depth = 1usize;
            let mut end = after.len();
            for (i, c) in after.char_indices() {
                match c {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            end = i;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            s = &after[end..];
            continue;
        }
        // the shell's own names are no parameters: a name in capitals
        // (`${PIPESTATUS[0]}`, `${HOME}`), a positional one (`${1}`), an
        // array subscript (`${arr[0]}`) and the specials (`${?}`, `${#}`,
        // `${@}`, `${*}`, `${$}`, which leave `name` empty)
        let shell = name.chars().any(|c| c.is_ascii_uppercase())
            || name.starts_with(|c: char| c.is_ascii_digit())
            || after.starts_with('[');
        if !name.is_empty()
            && !defaulted
            && !shell
            && !["branch", "src"].contains(&name.as_str())
            && !out.contains(&name)
        {
            out.push(name);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_s_parameters_without_a_default_are_required() {
        let bf = "[jobs.a]\nabout = \"x\"\ncommand = \"\"\"run -p ${crate} ${t:+--test $t} ${filter:-} ${branch} ${test}\"\"\"\n[jobs.b]\ncommand = \"\"\"${other}\"\"\"\n";
        assert_eq!(
            required_params(bf, "a"),
            vec!["crate".to_string(), "test".to_string()]
        );
        assert_eq!(required_params(bf, "b"), vec!["other".to_string()]);
        assert!(required_params(bf, "none").is_empty());
        let shell = "[jobs.s]\ncommand = \"\"\"x | tee o; exit ${PIPESTATUS[0]} ${need}\"\"\"\n";
        assert_eq!(
            required_params(shell, "s"),
            vec!["need".to_string()],
            "the shell's own names are no parameters"
        );
    }

    #[test]
    fn the_shell_s_own_names_are_no_parameters() {
        let bf = "[jobs.s]\ncommand = \"\"\"x | tee o; rc=${PIPESTATUS[0]} ${arr[1]} ${1} ${10} ${?} ${#} ${@} ${*} ${$} ${HOME} ${branch}; exit $rc\"\"\"\n";
        assert!(required_params(bf, "s").is_empty());
        let param = "[jobs.p]\ncommand = \"\"\"git checkout ${branch} && run ${needed}; exit ${PIPESTATUS[0]}\"\"\"\n";
        assert_eq!(required_params(param, "p"), vec!["needed".to_string()]);
    }

    #[test]
    fn the_real_benchfile_s_lint_needs_no_parameter() {
        let bf = include_str!("../../tools/bench/Benchfile");
        assert!(bf.contains("[jobs.lint]"), "the Benchfile has a lint job");
        assert!(
            required_params(bf, "lint").is_empty(),
            "lint needs {:?}",
            required_params(bf, "lint")
        );
        // whatever any real job needs is a parameter name, never the shell's
        for head in bf.lines().filter_map(|l| l.strip_prefix("[jobs.")) {
            let job = head.trim_end_matches(']');
            for p in required_params(bf, job) {
                assert!(
                    p.starts_with(|c: char| c.is_ascii_lowercase()),
                    "job {job} needs `{p}`, a shell name"
                );
            }
        }
    }

    #[test]
    fn branch_is_always_given_and_a_parameter_beside_it_stays_required() {
        // `branch` is exempt (bench-remote always sends it), so a job
        // reading `${branch}` alone needs nothing more, and one reading
        // `${crate}` beside it needs `crate`
        let bf = "[jobs.b]\ncommand = \"\"\"git log ${branch}\"\"\"\n[jobs.c]\ncommand = \"\"\"test ${branch} -p ${crate}\"\"\"\n";
        assert!(required_params(bf, "b").is_empty());
        assert_eq!(required_params(bf, "c"), vec!["crate".to_string()]);
    }

    #[test]
    fn a_parameter_used_only_inside_a_default_form_is_optional() {
        // egui-pop-test's own shape: a whole-crate run passes no `test=`
        let bf = "[jobs.t]\ncommand = \"\"\"cargo nextest run -p ${crate} ${test:+--test ${test}} ${filter:-${test}} ${feat:+-F ${features}}\"\"\"\n";
        assert_eq!(required_params(bf, "t"), vec!["crate".to_string()]);
        let both = "[jobs.u]\ncommand = \"\"\"${test:+--test ${test}} then ${test}\"\"\"\n";
        assert_eq!(
            required_params(both, "u"),
            vec!["test".to_string()],
            "a name also used bare outside the form stays required"
        );
    }

    #[test]
    fn a_failure_keeps_the_lines_that_say_what_failed() {
        let lines: Vec<String> = [
            "        PASS [   0.1s] a::b ok",
            "        FAIL [   2.0s] a::c broken",
            "error: test run failed",
            "bench: refused: parameter test is not set (run <job> test=...)",
            "noise",
        ]
        .iter()
        .map(ToString::to_string)
        .collect();
        let got = failure_lines(&lines);
        assert_eq!(got.len(), 3);
        assert!(got[0].starts_with("FAIL ["));
        assert_eq!(
            failure_class(2),
            "refused by the box (a parameter missing or invalid)"
        );
        assert_eq!(failure_class(100), "tests failed");
    }

    #[test]
    fn a_job_that_builds_is_preceded_by_a_check_with_its_branch_and_crate() {
        let req = parse_args(&[
            "test-crate",
            "branch=b",
            "crate=x",
            "test=t",
            "ext_job_id=j",
        ])
        .unwrap();
        let c = check_for(&req).unwrap();
        assert_eq!(c.job, "check");
        assert_eq!(c.param("crate"), Some("x"));
        assert_eq!(c.param("test"), None);
        assert_eq!(c.param("ext_job_id"), Some("j-check"));
        let e = parse_args(&["egui-pop-test", "egui_pop=f", "crate=y", "test=t"]).unwrap();
        assert_eq!(check_for(&e).unwrap().job, "egui-pop-check");
        assert!(check_for(&parse_args(&["check", "crate=x"]).unwrap()).is_none());
    }

    #[test]
    fn a_push_from_a_new_branch_runs_that_branch_and_its_check_the_pushed_code() {
        let mut req = parse_args(&["test-crate", "crate=new-crate", "--push"]).unwrap();
        // what set_branch and prepare add: the current branch, then src=
        let branch = branch_for(Some("feat/new-crate"), req.push).unwrap();
        req.params.insert(0, ("branch".into(), branch));
        req.params.push(("src".into(), "helios-local-1".into()));
        assert_eq!(req.param("branch"), Some("feat/new-crate"));
        let c = check_for(&req).unwrap();
        assert_eq!(c.param("branch"), Some("feat/new-crate"), "never main");
        assert_eq!(c.param("src"), Some("helios-local-1"));
        assert!(
            branch_for(None, true).unwrap_err().contains("detached"),
            "a detached HEAD is refused"
        );
        assert!(branch_for(Some("HEAD"), true).is_err());
    }

    #[test]
    fn an_implicit_main_is_refused_an_explicit_one_and_a_worktree_branch_pass() {
        // from the main checkout, no branch= given: refused, with or without --push
        for push in [false, true] {
            let why = branch_for(Some("main"), push).unwrap_err();
            assert_eq!(why, MAIN_REFUSED);
            assert!(
                why.contains("branch=main") && why.contains("worktree"),
                "{why}"
            );
        }
        // a worktree's branch goes through unchanged
        assert_eq!(
            branch_for(Some("feat/5356-x"), false).as_deref(),
            Ok("feat/5356-x")
        );
        assert_eq!(
            branch_for(Some("mainline"), true).as_deref(),
            Ok("mainline")
        );
        // an explicit branch=main is kept as given: set_branch only asks
        // branch_for when no branch= is there
        let req = parse_args(&["check", "branch=main"]).unwrap();
        assert_eq!(req.param("branch"), Some("main"));
    }

    #[test]
    fn cancel_takes_one_job_name() {
        assert_eq!(
            parse_cancel(&["helios-wip-undo-lint"]).as_deref(),
            Some("x:helios-wip-undo-lint")
        );
        assert_eq!(
            parse_cancel(&["x:helios-wip-undo-lint"]).as_deref(),
            Some("x:helios-wip-undo-lint")
        );
        assert_eq!(
            parse_cancel(&["helios-feat/x-check"]).as_deref(),
            Some(format!("x:{}", clean_ext_job_id("helios-feat/x-check")).as_str())
        );
        assert!(parse_cancel(&[]).is_none());
        assert!(parse_cancel(&["a", "b"]).is_none());
        assert!(parse_cancel(&["--branch"]).is_none());
        assert!(parse_cancel(&["x:"]).is_none());
    }

    #[test]
    fn the_box_s_own_check_builds_the_pushed_code() {
        // the box passes a job's `first` only the parameters it lists:
        // without `src` the check of a --push run builds the branch from
        // GitHub instead of the code sent
        let bf = include_str!("../../tools/bench/Benchfile");
        let firsts: Vec<&str> = bf.lines().filter(|l| l.starts_with("first = ")).collect();
        assert!(!firsts.is_empty());
        for l in firsts {
            assert!(l.contains("\"branch\"") && l.contains("\"src\""), "{l}");
            // one check per branch head, shared by every job on it: a
            // `crate` would queue one per job, serialised on the target
            assert!(!l.contains("\"crate\""), "{l}");
        }
    }

    #[test]
    fn help_never_queues_and_an_unknown_job_is_refused_here() {
        for args in [
            &["help"][..],
            &["--help"],
            &["-h"],
            &["help", "branch=x"],
            &["test", "--help"],
            &["--push", "-h"],
        ] {
            assert!(wants_help(args), "{args:?}");
        }
        assert!(!wants_help(&["test", "branch=help-me"]));
        let bf = "[jobs.check]\ncommand = \"\"\n[jobs.test]\ncommand = \"\"\n";
        assert_eq!(benchfile_jobs(bf), ["check", "test"]);
        assert_eq!(unknown_job("test", bf), None);
        let why = unknown_job("tests", bf).unwrap();
        assert!(
            why.contains("`tests`") && why.contains("check, test"),
            "{why}"
        );
        let real = include_str!("../../tools/bench/Benchfile");
        assert!(unknown_job("help", real).is_some());
        assert_eq!(unknown_job("test-affected", real), None);
    }

    #[test]
    fn results_go_to_the_current_checkout_not_cargo_target_dir() {
        let root = Path::new("/w/helios");
        assert_eq!(
            results_dir(Some(Path::new("/w/helios-wt")), root, "j1"),
            Path::new("/w/helios-wt/target/bench-remote/j1")
        );
        assert_eq!(
            results_dir(None, root, "j1"),
            Path::new("/w/helios/target/bench-remote/j1")
        );
    }

    #[test]
    fn expect_fail_is_kept_here_and_not_sent() {
        let req = parse_args(&["test-crate", "crate=x", "expect=fail"]).unwrap();
        assert!(req.expect_fail);
        assert!(req.params.iter().all(|(k, _)| k != "expect"));
    }

    /// `health`'s queue as the box answers it, trimmed to what is read.
    const HEALTH: &str = r#"{
      "status": "ok",
      "queue": {
        "mode": "open",
        "running": [
          {"project": "helios", "job": "test-affected", "threads": [1, 2, 3, 4, 5],
           "memory": 10737418240, "id": "20261028-103218-d1ba", "eta_end": 1793183036}
        ],
        "waiting": [
          {"project": "helios", "job": "test-affected", "cores": 5, "memory": 10737418240,
           "waiting": "needs 10.0 GB of memory, 4.0 GB free (held by helios/test-affected 10.0 GB)",
           "id": "20261028-104708-16ad", "position": 1, "eta_start": 1793183036, "ahead": []},
          {"project": "helios", "job": "egui-pop-snapshots", "cores": 5, "memory": 7516192768,
           "waiting": "needs 7.0 GB of memory, 4.0 GB free (held by helios/test-affected 10.0 GB)",
           "id": "20261028-104742-163c", "position": 2, "eta_start": 1793185209.4,
           "ahead": [{"project": "helios", "job": "test-affected", "threads": 5,
                      "memory": 10737418240, "params": "branch=wip/x"}]},
          {"project": "egui-pop", "job": "gate", "cores": 5, "memory": 7516192768,
           "waiting": "a job ahead has no history", "id": "20261028-104800-0000",
           "position": 3, "eta_start": null, "ahead": []}
        ],
        "capacity": {"threads": 10, "memory": 15032385536}
      }
    }"#;

    fn health() -> Value {
        parse_json(HEALTH).expect("the sample parses")
    }

    #[test]
    fn the_capacity_line_comes_from_health() {
        assert_eq!(
            capacity_line(&health(), "20261028-104742-163c").as_deref(),
            Some(
                "box: 10 threads, 14.0 GB for jobs; in use 5 threads, 10.0 GB \
                 (1 running, 3 waiting); this job 5 threads, 7.0 GB"
            )
        );
        assert!(
            capacity_line(&health(), "20261028-103218-d1ba")
                .is_some_and(|l| l.ends_with("this job 5 threads, 10.0 GB")),
            "a running job's threads are a list"
        );
        assert_eq!(capacity_line(&health(), "unknown-id"), None);
        let mut h = health();
        h["queue"].as_object_mut().unwrap().remove("capacity");
        assert_eq!(capacity_line(&h, "20261028-104742-163c"), None);
    }

    #[test]
    fn a_waiting_job_has_its_place() {
        let Some(Place::Waiting(w)) = job_place(&health(), "20261028-104742-163c") else {
            panic!("waiting");
        };
        assert_eq!(
            w,
            Waiting {
                position: 2,
                ahead: vec!["helios/test-affected".into()],
                why: "needs 7.0 GB of memory, 4.0 GB free (held by helios/test-affected 10.0 GB)"
                    .into(),
                eta_start: Some(1_793_185_209),
            }
        );
        assert_eq!(
            waiting_line(&w, 1_793_185_209 - 35 * 60 - 10),
            "queued: position 2, 1 ahead (helios/test-affected); needs 7.0 GB of memory, \
             4.0 GB free (held by helios/test-affected 10.0 GB); start in ~36 min"
        );
        assert!(waiting_line(&w, 1_793_185_209).ends_with("start within a minute"));
        let Some(Place::Waiting(w)) = job_place(&health(), "20261028-104800-0000") else {
            panic!("waiting");
        };
        assert_eq!(w.eta_start, None);
        assert_eq!(
            waiting_line(&w, 0),
            "queued: position 3, none ahead; a job ahead has no history; start unknown"
        );
    }

    #[test]
    fn a_started_or_unreadable_job_has_no_waiting_line() {
        let h = health();
        assert_eq!(job_place(&h, "20261028-103218-d1ba"), Some(Place::Started));
        assert_eq!(job_place(&h, "done-and-gone"), Some(Place::Started));
        assert_eq!(job_place(&Value::Null, "20261028-104742-163c"), None);
        assert_eq!(
            job_place(&parse_json(r#"{"status": "ok"}"#).unwrap(), "x"),
            None
        );
        let mut h = health();
        h["queue"]["waiting"][1]
            .as_object_mut()
            .unwrap()
            .remove("position");
        assert_eq!(job_place(&h, "20261028-104742-163c"), None);
    }

    #[test]
    fn box_answers_parse_after_their_state_line() {
        let v = parse_json("ok\n{\"threads\": 10}\n").expect("parses");
        assert_eq!(v["threads"], 10);
        assert_eq!(parse_json("ok\n"), None);
        assert_eq!(parse_json("{ not json"), None);
    }

    #[test]
    fn a_waiting_line_changes_with_the_minute_of_its_estimate() {
        let w = |eta| Waiting {
            position: 1,
            ahead: vec![],
            why: "x".into(),
            eta_start: Some(eta),
        };
        assert_eq!(w(600).key(), w(659).key());
        assert_ne!(w(600).key(), w(660).key());
    }

    #[test]
    fn a_linked_worktree_building_outside_itself_is_warned() {
        let root = Path::new("/work/helios-wt");
        assert!(
            shared_target_warning(true, Some(Path::new("/work/helios/target")), root).is_some()
        );
        assert!(shared_target_warning(true, None, root).is_none());
        assert!(
            shared_target_warning(true, Some(Path::new("/work/helios-wt/target")), root).is_none()
        );
        assert!(
            shared_target_warning(false, Some(Path::new("/work/helios/target")), root).is_none()
        );
    }

    #[test]
    fn a_run_on_a_throttled_box_is_flagged() {
        assert_eq!(conditions_warning(r#"{"comparable": true}"#), None);
        assert_eq!(conditions_warning("not json"), None);
        let w = conditions_warning(
            r#"{"comparable": false, "flags": ["throttled"], "throttle_events": 737,
                "cpu_temp": {"max": 96.0}}"#,
        )
        .expect("a warning");
        assert!(
            w.contains("throttled") && w.contains("737") && w.contains("96 °C"),
            "{w}"
        );
    }

    #[test]
    fn each_checkout_pushes_under_its_own_name() {
        let a = pushed_name(Path::new("/w/helios"), "s");
        assert_eq!(a, pushed_name(Path::new("/w/helios"), "s"), "stable");
        assert_ne!(
            a,
            pushed_name(Path::new("/w/helios/.claude/worktrees/x"), "s")
        );
        assert!(a.starts_with("helios-local-") && valid_value(&a));
        // the box's name rule: [a-z][a-z0-9-]{0,30}
        assert!(
            a.len() <= 31
                && a.bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        );
    }

    #[test]
    fn two_submits_from_one_worktree_push_under_different_names() {
        // removing one run's tree must never take the tree a newer run of
        // the same worktree still waits to copy
        let root = Path::new("/w/helios-5420");
        let push = req("test-crate", &[("crate", "x")], true);
        let first = pushed_src(&push, root, &submit_token()).unwrap();
        let second = pushed_src(&push, root, &submit_token()).unwrap();
        assert_ne!(first, second);
        let prefix = format!("helios-local-{:08x}-", fnv1a(&root.to_string_lossy()));
        assert!(first.starts_with(&prefix) && second.starts_with(&prefix));
        assert_eq!(pushed_src(&req("test-crate", &[], false), root, "s"), None);
    }

    #[test]
    fn an_egui_pop_job_pushed_from_helios_carries_no_helios_src() {
        let root = Path::new("/w/helios");
        for job in ["egui-pop-gate", "egui-pop-test", "egui-pop-check"] {
            let mut r = parse_args(&[job, "egui_pop=fix/x", "--push"]).unwrap();
            assert!(builds_egui_pop(&r), "{job}");
            assert_eq!(pushed_src(&r, root, "s"), None, "{job}");
            assert!(drop_foreign_push(&mut r), "{job}");
            assert!(!r.push && r.param("src").is_none(), "{job}");
        }
        let mut chain = chain_req(Chain::EguiPop, &[("egui_pop", "fix/x")]);
        chain.push = true;
        assert_eq!(pushed_src(&chain, root, "s"), None);
        assert!(drop_foreign_push(&mut chain));
        assert!(
            chain_steps(Chain::EguiPop, &chain)
                .iter()
                .all(|s| !s.req.push && s.req.param("src").is_none())
        );
        // Helios's own jobs still run the pushed tree
        let mut helios = parse_args(&["journey", "--push"]).unwrap();
        assert!(!drop_foreign_push(&mut helios) && helios.push);
        assert!(pushed_src(&helios, root, "s").is_some());
    }

    #[test]
    fn the_follower_takes_its_own_submit_line_and_the_box_status_of_that_id() {
        let lines = |v: &[&str]| v.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        let mine = "20261121-105929-fa73";
        let other = "20261121-105354-efc1";
        let out = lines(&[
            // the `first` check is queued before the job
            "mcu-job: job 20261121-105929-aaaa (job check branch=b) queued",
            "mcu-job: job 20261121-105929-fa73 (job journey branch=b after_ok=20261121-105929-aaaa ext_job_id=helios-b-journey) queued",
            // another journey's lines, ending first and green
            "mcu-job: job 20261121-105354-efc1 (job journey branch=c) queued",
            "mcu-job: 20261121-105354-efc1 exit 0",
        ]);
        assert_eq!(submitted_id(&out, "journey"), Some(mine));
        assert_eq!(submitted_id(&out, "check"), Some("20261121-105929-aaaa"));
        assert_eq!(submitted_id(&out, "test-crate"), None);
        // the box says the submitted job failed: that is the exit
        let failed = parse_json(&format!(r#"{{"id": "{mine}", "state": "exit 101"}}"#)).unwrap();
        assert_eq!(
            job_verdict(mine, Some(&failed), &out, Some(0)),
            Verdict::Ended(Outcome::Exit(101))
        );
        // still queued on the box: followed again, never green
        let queued = parse_json(&format!(r#"{{"id": "{mine}", "state": "queued"}}"#)).unwrap();
        assert_eq!(
            job_verdict(mine, Some(&queued), &out, Some(0)),
            Verdict::Pending
        );
        // an answer about another job is not this job's
        let theirs = parse_json(&format!(r#"{{"id": "{other}", "state": "exit 0"}}"#)).unwrap();
        assert_eq!(
            job_verdict(mine, Some(&theirs), &out, Some(0)),
            Verdict::Pending
        );
        // no answer from the box: this id's exit line, not another's
        let mut with_mine = out.clone();
        with_mine.push(format!("mcu-job: {mine} exit 1"));
        assert_eq!(
            job_verdict(mine, None, &with_mine, Some(0)),
            Verdict::Ended(Outcome::Exit(1))
        );
        let cancelled = parse_json(&format!(
            r#"{{"id": "{mine}", "state": "exit 130 (cancelled)"}}"#
        ))
        .unwrap();
        assert_eq!(status_exit(&cancelled, mine), Some(130));
        let unavailable =
            parse_json(&format!(r#"{{"id": "{mine}", "state": "exit 75"}}"#)).unwrap();
        assert_eq!(
            job_verdict(mine, Some(&unavailable), &out, Some(0)),
            Verdict::Ended(Outcome::Unavailable)
        );
    }

    fn req(job: &str, params: &[(&str, &str)], push: bool) -> Request {
        Request {
            job: job.into(),
            params: params
                .iter()
                .map(|(k, v)| ((*k).into(), (*v).into()))
                .collect(),
            push,
            ..Request::default()
        }
    }

    fn owned(params: &[(&str, &str)]) -> Vec<(String, String)> {
        params
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect()
    }

    #[test]
    fn a_job_is_named_after_its_project_branch_and_job() {
        assert_eq!(
            default_ext_job_id("test-affected", &owned(&[("branch", "wip/bench-remote")])),
            "helios-wip-bench-remote-test-affected"
        );
        assert_eq!(
            default_ext_job_id(
                "egui-pop-gate",
                &owned(&[("branch", "main"), ("egui_pop", "feat/dock+tabs")])
            ),
            "egui-pop-feat-dock-tabs-gate",
            "egui-pop's jobs go by their egui_pop= branch"
        );
        assert_eq!(
            default_ext_job_id("egui-pop-snapshots", &[]),
            "egui-pop-main-snapshots"
        );
        assert_eq!(default_ext_job_id("lint", &[]), "helios-main-lint");
    }

    #[test]
    fn different_runs_of_one_job_on_one_branch_get_different_names() {
        let id = |p: &[(&str, &str)]| default_ext_job_id("test-crate", &owned(p));
        let gui = id(&[("branch", "fix/x"), ("crate", "helios-gui")]);
        let connect = id(&[("branch", "fix/x"), ("crate", "helios-connect")]);
        assert_ne!(gui, connect, "two crates keep apart");
        assert!(gui.starts_with("helios-fix-x-test-crate-"), "{gui}");
        assert_ne!(
            gui,
            id(&[
                ("branch", "fix/x"),
                ("crate", "helios-gui"),
                ("test", "lib")
            ]),
            "a test target keeps apart"
        );
        assert_ne!(
            id(&[("crate", "a"), ("filter", "x")]),
            id(&[("crate", "a"), ("filter", "y")]),
            "a filter keeps apart"
        );
        // the same run, whatever the order and the queueing, replaces itself
        assert_eq!(
            id(&[("branch", "fix/x"), ("crate", "a"), ("test", "t")]),
            id(&[
                ("test", "t"),
                ("priority", "high"),
                ("crate", "a"),
                ("branch", "fix/x"),
                ("src", "helios-local-1"),
            ])
        );
        let long = id(&[("branch", &"feature/".repeat(12)), ("crate", "helios-gui")]);
        assert!(box_accepts(&long), "{long}");
        let egui = default_ext_job_id(
            "egui-pop-test",
            &owned(&[("egui_pop", "feat/dock"), ("crate", "egui-pop")]),
        );
        assert!(egui.starts_with("egui-pop-feat-dock-test-"), "{egui}");
    }

    #[test]
    fn a_name_given_by_hand_is_kept_and_made_acceptable() {
        let r = parse_args(&["test-crate", "crate=a", "ext_job_id=mine-1"]).unwrap();
        assert_eq!(r.param("ext_job_id"), Some("mine-1"));
        let r = parse_args(&["test-crate", "crate=a", "ext_job_id=fix/a@b"]).unwrap();
        assert_eq!(r.param("ext_job_id"), Some("fix-a-b"));
        assert!(box_accepts(&clean_ext_job_id(&"/x".repeat(50))));
        assert!(parse_args(&["test-crate", "crate=a", "ext_job_id="]).is_none());
        assert!(parse_args(&["--chain", "helios", "ext_job_id=x"]).is_none());
    }

    #[test]
    fn a_filter_may_name_a_test_path_or_several_names() {
        assert_eq!(
            encode_filter("tests::undo::redo").as_deref(),
            Some("tests@undo@redo")
        );
        assert_eq!(encode_filter(" a::b  c ").as_deref(), Some("a@b+c"));
        assert_eq!(encode_filter("plain_name").as_deref(), Some("plain_name"));
        assert_eq!(encode_filter("a:b"), None, "a lone colon is no test path");
        assert_eq!(encode_filter(""), None);
        let r = parse_args(&["test-crate", "crate=a", "filter=m::t other"]).unwrap();
        assert_eq!(r.param("filter"), Some("m@t+other"));
        assert!(parse_args(&["test-crate", "filter=a;b"]).is_none());
    }

    /// A job's section of the Benchfile, up to the next table.
    fn job_section<'a>(bf: &'a str, job: &str) -> &'a str {
        let head = format!("[jobs.{job}]");
        let start = bf.find(&head).unwrap() + head.len();
        let section = &bf[start..];
        &section[..section.find("\n[").unwrap_or(section.len())]
    }

    #[test]
    fn check_crate_selects_that_crate_alone() {
        // `${c:+-p $c} ${c:---workspace}` rendered `-p X X` with a crate:
        // the check ran on the workspace, never on the crate alone
        let bf = include_str!("../../tools/bench/Benchfile");
        let pick = r#"if [ -n "$c" ]; then sel="-p $c"; else sel=--workspace; fi;"#;
        for job in ["check", "egui-pop-check"] {
            let section = job_section(bf, job);
            assert!(section.contains(pick), "{job} picks -p or --workspace");
            assert!(section.contains("--message-format short $sel"), "{job}");
            assert!(
                !section.contains("${c:-"),
                "{job}: the crate never stands in as a default"
            );
        }
        let render = |c: &str| {
            let out = Command::new("sh")
                .arg("-c")
                .arg(format!(r#"c="$1"; {pick} printf '%s|' $sel"#))
                .args(["sh", c])
                .output()
                .unwrap();
            String::from_utf8(out.stdout).unwrap()
        };
        assert_eq!(render("helios-storage-ui"), "-p|helios-storage-ui|");
        assert_eq!(render(""), "--workspace|");
    }

    #[test]
    fn every_building_job_keeps_the_times_of_unchanged_files() {
        // the box clones each job's source afresh: the runner gives the
        // unchanged files their old times back (`source_times`), and the
        // copy keeps them, else cargo rebuilds every workspace crate
        let bf = include_str!("../../tools/bench/Benchfile");
        let storage = bf.split("\n[storage]\n").nth(1).unwrap();
        let mut seen = 0;
        for job in benchfile_jobs(bf) {
            let section = job_section(bf, &job);
            if !section.contains(" . /tmp/w/helios/") && !section.contains(" . /tmp/w/egui-pop/") {
                continue;
            }
            let Some(mounts) = section
                .lines()
                .find(|l| l.starts_with("mounts = "))
                .map(|l| l.replace(' ', ""))
            else {
                continue;
            };
            let Some(at) = mounts.find(r#"="/target""#) else {
                continue;
            };
            seen += 1;
            assert!(
                section.contains("cp -r --preserve=mode,timestamps . /tmp/w/"),
                "{job}: the copy keeps the times"
            );
            assert!(
                section.contains("\nsource_times = \"/target\"\n"),
                "{job}: source_times on /target"
            );
            // the quoted mount before `= "/target"`: `"<storage>/<sub>"`
            let name = mounts[..at]
                .strip_suffix('"')
                .and_then(|m| m.rsplit_once('"'))
                .and_then(|(_, m)| m.split('/').next())
                .unwrap();
            let line = storage
                .lines()
                .find(|l| l.starts_with(&format!("{name} = ")))
                .unwrap_or_else(|| panic!("{job}: storage {name}"));
            assert!(line.contains("lock = true"), "{job}: {name} is lock = true");
        }
        assert!(seen > 40);
    }

    #[test]
    fn the_test_jobs_turn_the_filter_back_and_run_lib_tests() {
        let bf = include_str!("../../tools/bench/Benchfile");
        for job in ["test-crate", "egui-pop-test", "egui-pop-test-1p"] {
            let head = format!("[jobs.{job}]");
            let start = bf.find(&head).unwrap() + head.len();
            let section = &bf[start..];
            let section = &section[..section.find("\n[").unwrap_or(section.len())];
            assert!(
                section.contains(r#"f="${filter:-}"; f="${f//@/::}"; f="${f//+/ }""#),
                "{job} decodes filter="
            );
            // test-crate takes several targets (`test=a+b`), the others one.
            assert!(
                section.contains("lib) sel=\"--lib\"")
                    || section.contains(r#"if [ "$m" = lib ]; then sel="$sel --lib""#),
                "{job} runs test=lib"
            );
            assert!(
                !required_params(bf, job).contains(&"f".to_string()),
                "{job}: the decoded filter is the shell's"
            );
        }
    }

    /// What the box accepts as an `ext_job_id`.
    fn box_accepts(name: &str) -> bool {
        name.len() <= EXT_ID_MAX
            && name.starts_with(|c: char| c.is_ascii_alphanumeric())
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
    }

    #[test]
    fn a_job_name_is_sanitised_for_the_box() {
        for branch in ["a@b", "x/y/z", "ünïcode", "-lead", "v1.2_rc"] {
            let name = ext_job_id("helios", branch, "lint");
            assert!(box_accepts(&name), "{name}");
        }
        assert_eq!(
            ext_job_id("helios", "v1.2_rc", "lint"),
            "helios-v1.2_rc-lint"
        );
        let long = "feature/".repeat(12);
        let a = ext_job_id("helios", &long, "test-affected");
        let b = ext_job_id("helios", &format!("{long}x"), "test-affected");
        assert!(box_accepts(&a) && box_accepts(&b), "{a} {b}");
        assert!(a.ends_with("-test-affected"), "the job is kept: {a}");
        assert!(a.starts_with("helios-feature-"), "{a}");
        assert_ne!(a, b, "two long branches keep apart");
        assert_eq!(a, ext_job_id("helios", &long, "test-affected"), "stable");
    }

    #[test]
    fn egui_pop_jobs_come_first_unless_told_otherwise() {
        assert_eq!(default_priority("egui-pop-gate"), Some("high"));
        assert_eq!(default_priority("test"), None);
        assert_eq!(
            parse_args(&["egui-pop-gate", "--priority", "normal"]),
            Some(req("egui-pop-gate", &[("priority", "normal")], false))
        );
        assert_eq!(
            parse_args(&["test", "--priority", "high"]),
            Some(req("test", &[("priority", "high")], false))
        );
        assert_eq!(parse_args(&["test", "--priority", "urgent"]), None);
        assert_eq!(parse_args(&["test", "--priority"]), None);
        assert_eq!(
            parse_args(&["test", "--priority", "high", "priority=high"]),
            None,
            "once"
        );
    }

    fn chain_req(chain: Chain, params: &[(&str, &str)]) -> Request {
        Request {
            chain: Some(chain),
            ..req("", params, false)
        }
    }

    #[test]
    fn chains_parse() {
        assert_eq!(
            parse_args(&["--chain", "egui-pop", "egui_pop=feat/dock"]),
            Some(chain_req(Chain::EguiPop, &[("egui_pop", "feat/dock")]))
        );
        assert_eq!(
            parse_args(&["--chain", "helios", "--release", "branch=wip/x"]),
            Some(chain_req(
                Chain::Helios { release: true },
                &[("branch", "wip/x")]
            ))
        );
        assert_eq!(
            parse_args(&["--release", "--chain", "helios"]),
            Some(chain_req(Chain::Helios { release: true }, &[])),
            "in any order"
        );
        assert_eq!(parse_args(&["--chain", "egui-pop", "--release"]), None);
        assert_eq!(parse_args(&["test", "--release"]), None);
        assert_eq!(parse_args(&["--chain", "helios", "lint"]), None, "no job");
        assert_eq!(parse_args(&["--chain", "helios", "--affected"]), None);
        assert_eq!(parse_args(&["--chain", "other"]), None);
        assert_eq!(parse_args(&["--chain"]), None);
        assert_eq!(
            parse_args(&["--chain", "helios", "--chain", "egui-pop"]),
            None
        );
        for linked in ["ext_job_id=x", "after=x:a", "after_ok=x:a"] {
            assert_eq!(parse_args(&["--chain", "helios", linked]), None, "{linked}");
        }
    }

    #[test]
    fn the_egui_pop_chain_runs_its_steps_in_turn_at_high_priority() {
        let r = chain_req(
            Chain::EguiPop,
            &[("branch", "main"), ("egui_pop", "feat/dock")],
        );
        let steps = chain_steps(Chain::EguiPop, &r);
        assert_eq!(
            chain_text(&steps),
            "catalogues = egui-pop-catalogues branch=main egui_pop=feat/dock priority=high \
             ext_job_id=egui-pop-feat-dock-catalogues\n\
             snapshots = egui-pop-snapshots branch=main egui_pop=feat/dock \
             ext_job_id=egui-pop-feat-dock-snapshots after_ok=catalogues\n\
             gate = egui-pop-gate branch=main egui_pop=feat/dock \
             ext_job_id=egui-pop-feat-dock-gate after_ok=snapshots\n"
        );
        let normal = chain_req(
            Chain::EguiPop,
            &[("branch", "main"), ("priority", "normal")],
        );
        assert!(
            chain_steps(Chain::EguiPop, &normal)
                .iter()
                .all(|s| s.req.param("priority").is_none()),
            "--priority normal"
        );
    }

    #[test]
    fn the_helios_chain_releases_after_lint_and_tests() {
        let r = chain_req(
            Chain::Helios { release: true },
            &[("branch", "wip/x"), ("base", "main")],
        );
        let steps = chain_steps(Chain::Helios { release: true }, &r);
        assert_eq!(
            chain_text(&steps),
            "lint = lint branch=wip/x ext_job_id=helios-wip-x-lint\n\
             test = test-affected branch=wip/x base=main ext_job_id=helios-wip-x-test-affected\n\
             release = release branch=wip/x ext_job_id=helios-wip-x-release after_ok=lint,test\n"
        );
        let without = chain_steps(Chain::Helios { release: false }, &r);
        assert_eq!(
            without.iter().map(|s| s.name).collect::<Vec<_>>(),
            ["lint", "test"]
        );
        assert!(
            without.iter().all(|s| s.after_ok.is_empty()),
            "side by side"
        );
        let high = chain_req(
            Chain::Helios { release: false },
            &[("branch", "x"), ("priority", "high")],
        );
        let steps = chain_steps(Chain::Helios { release: false }, &high);
        assert_eq!(steps[0].req.param("priority"), Some("high"));
        assert_eq!(steps[1].req.param("priority"), None, "bumped in its turn");
        let pushed = Request {
            push: true,
            ..chain_req(Chain::EguiPop, &[("src", "helios-local-1")])
        };
        assert!(
            chain_steps(Chain::EguiPop, &pushed)
                .iter()
                .all(|s| s.req.push && s.req.param("src") == Some("helios-local-1"))
        );
    }

    #[test]
    fn a_chain_gives_each_step_its_id() {
        let lines = |v: &[&str]| v.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        assert_eq!(
            chain_ids(&lines(&[
                "bench-job: job 20261028-120000-aaaa (job lint ...) queued",
                "bench-job: chain: lint=20261028-120000-aaaa test=20261028-120001-bbbb",
            ])),
            Some(vec![
                ("lint".into(), "20261028-120000-aaaa".into()),
                ("test".into(), "20261028-120001-bbbb".into()),
            ])
        );
        assert_eq!(chain_ids(&lines(&["bench: refused"])), None);
        assert_eq!(chain_ids(&lines(&["bench-job: chain: lint=bad;id"])), None);
        assert_eq!(step_result(79), "skipped: a step before failed (79)");
    }

    #[test]
    fn dependencies_name_job_ids_or_ext_job_ids() {
        assert_eq!(
            parse_args(&[
                "release",
                "after_ok=x:helios-main-lint,20261028-104512-3f2a"
            ]),
            Some(req(
                "release",
                &[("after_ok", "x:helios-main-lint,20261028-104512-3f2a")],
                false
            ))
        );
        assert!(parse_args(&["release", "after=x:a,x:b"]).is_some());
        assert_eq!(parse_args(&["release", "after_ok=x:a/b"]), None);
        assert_eq!(parse_args(&["release", "after_ok=a,,b"]), None);
        assert_eq!(
            parse_args(&["release", "branch=a,b"]),
            None,
            "commas only there"
        );
    }

    #[test]
    fn affected_takes_no_job_and_passes_the_base_to_its_test_job() {
        let r = parse_args(&["--affected", "base=main", "--push"]).expect("parses");
        assert!(r.affected && r.push && r.job.is_empty());
        assert_eq!(parse_args(&["--affected", "test"]), None, "no job with it");
        let jobs: Vec<String> = ["lint", "test-affected", "raw-corpus"]
            .iter()
            .map(|j| (*j).to_string())
            .collect();
        let reqs = affected_requests(&req("", &[("branch", "x"), ("base", "main")], false), &jobs);
        assert_eq!(
            reqs,
            vec![
                req("lint", &[("branch", "x")], false),
                req("test-affected", &[("branch", "x"), ("base", "main")], false),
                req("raw-corpus", &[("branch", "x")], false),
            ]
        );
    }

    #[test]
    fn a_pushed_test_affected_gets_its_crates_from_the_client() {
        // the pushed source has no .git: the box cannot diff it
        assert!(wants_client_selection(&req("test-affected", &[], true)));
        assert!(wants_client_selection(&Request {
            chain: Some(Chain::Helios { release: false }),
            ..req("", &[], true)
        }));
        assert!(!wants_client_selection(&req("test-affected", &[], false)));
        assert!(!wants_client_selection(&req("test", &[], true)));
        assert!(!wants_client_selection(&Request {
            chain: Some(Chain::EguiPop),
            ..req("", &[], true)
        }));
        assert!(
            !wants_client_selection(&req("test-affected", &[("crates", "all")], true)),
            "given"
        );
        let r = parse_args(&["test-affected", "crates=helios-core+helios-gui", "--push"]);
        assert_eq!(
            r.and_then(|r| r.param("crates").map(str::to_string)),
            Some("helios-core+helios-gui".into()),
            "a valid box value"
        );
        // crates= goes to test-affected alone, in a series and in a chain
        let jobs: Vec<String> = ["lint", "test-affected"]
            .iter()
            .map(|j| (*j).to_string())
            .collect();
        let pushed = req("", &[("branch", "x"), ("crates", "none")], true);
        let reqs = affected_requests(&pushed, &jobs);
        assert_eq!(reqs[0].param("crates"), None);
        assert_eq!(reqs[1].param("crates"), Some("none"));
        let chain = Request {
            chain: Some(Chain::Helios { release: false }),
            ..pushed
        };
        let steps = chain_steps(Chain::Helios { release: false }, &chain);
        assert_eq!(steps[0].req.param("crates"), None);
        assert_eq!(steps[1].req.param("crates"), Some("none"));
    }

    #[test]
    fn a_series_exits_with_its_first_failure() {
        assert_eq!(combined(&[0, 0]), 0);
        assert_eq!(combined(&[0, 75, 0]), 75);
        assert_eq!(combined(&[75, 101, 1]), 101);
        assert_eq!(combined(&[]), 0);
    }

    #[test]
    fn arguments_parse() {
        assert_eq!(parse_args(&["test"]), Some(req("test", &[], false)));
        assert_eq!(
            parse_args(&["build", "branch=feature/x-1", "--push"]),
            Some(req("build", &[("branch", "feature/x-1")], true))
        );
        assert_eq!(
            parse_args(&["--push", "check-commits", "base=abc123"]),
            Some(req("check-commits", &[("base", "abc123")], true))
        );
        assert_eq!(parse_args(&[]), None, "a job is needed");
        assert_eq!(parse_args(&["--push"]), None);
        assert_eq!(parse_args(&["test", "build"]), None, "one job");
        assert_eq!(parse_args(&["test", "--fast"]), None, "unknown flag");
        assert_eq!(parse_args(&["test", "branch="]), None, "empty value");
        assert_eq!(parse_args(&["test", "branch=a b"]), None);
        assert_eq!(
            parse_args(&["test", "branch=a;rm"]),
            None,
            "shell characters"
        );
        assert_eq!(parse_args(&["test", "Branch=x"]), None, "lowercase keys");
        assert_eq!(parse_args(&["test", "branch=a", "branch=b"]), None, "twice");
        assert_eq!(
            parse_args(&["test", "src=x", "--push"]),
            None,
            "--push sets src"
        );
        assert_eq!(
            parse_args(&["test", "src=x"]),
            Some(req("test", &[("src", "x")], false))
        );
    }

    #[test]
    fn exit_codes_map() {
        assert_eq!(classify(Some(0)), Outcome::Exit(0));
        assert_eq!(classify(Some(1)), Outcome::Exit(1));
        assert_eq!(classify(Some(2)), Outcome::Exit(2));
        assert_eq!(classify(Some(75)), Outcome::Unavailable);
        assert_eq!(classify(Some(255)), Outcome::Lost);
        assert_eq!(classify(None), Outcome::Lost, "ssh killed by a signal");
        assert_eq!(classify(Some(300)), Outcome::Exit(1));
    }

    #[test]
    fn the_box_states_parse() {
        assert_eq!(box_state("ok\n"), BoxState::Ok);
        assert_eq!(
            box_state("degraded: gpu absent"),
            BoxState::Degraded("gpu absent".into())
        );
        assert_eq!(
            box_state("maintenance: new disk"),
            BoxState::Maintenance("new disk".into())
        );
        assert_eq!(box_state(""), BoxState::Degraded(String::new()));
    }

    #[test]
    fn job_lines_parse() {
        let id = "20261012-133225-3878";
        assert_eq!(
            queued_id("bench-job: job 20261012-133225-3878 (job build branch=main) queued"),
            Some(id)
        );
        assert_eq!(queued_id("bench: building image"), None);
        assert_eq!(final_exit(&format!("bench-job: {id} exit 0"), id), Some(0));
        assert_eq!(
            final_exit(&format!("bench-job: {id} exit 101"), id),
            Some(101)
        );
        assert_eq!(
            final_exit(&format!("bench-job: {id} exit 75"), id),
            Some(75)
        );
        assert_eq!(final_exit("bench-job: other-id exit 0", id), None);
        assert_eq!(final_exit(&format!("mcu-job: {id} exit 0"), id), Some(0));
        assert_eq!(
            queued_id("mcu-job: job 20261012-133225-3878 (job build branch=main) queued"),
            Some("20261012-133225-3878")
        );
        assert_eq!(final_exit(&format!("bench-job: {id} running"), id), None);
    }

    #[test]
    fn unavailable_reasons_come_from_the_box() {
        let lines = |v: &[&str]| v.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        assert_eq!(
            unavailable_reason(&lines(&[
                "bench-job: unavailable: the box is in maintenance: new disk"
            ])),
            "the box is in maintenance: new disk"
        );
        assert_eq!(
            unavailable_reason(&lines(&[
                "bench: started",
                "bench: gpu lost during the run"
            ])),
            "gpu lost during the run"
        );
        assert_eq!(unavailable_reason(&[]), "no reason given");
    }

    #[test]
    fn the_host_comes_from_the_configuration() {
        assert_eq!(destination("box.example"), "bench-helios@box.example");
        assert_eq!(destination("me@box.example"), "me@box.example");
        let env =
            "# the bench box\nexport HELIOS_BENCH_HOST=\"box.example\"\n\nHELIOS_BENCH_KEY=/k\n";
        assert_eq!(
            read_env(env, "HELIOS_BENCH_HOST").as_deref(),
            Some("box.example")
        );
        assert_eq!(read_env(env, "HELIOS_BENCH_KEY").as_deref(), Some("/k"));
        assert_eq!(read_env("#HELIOS_BENCH_HOST=x", "HELIOS_BENCH_HOST"), None);
        assert_eq!(read_env("HELIOS_BENCH_HOST=", "HELIOS_BENCH_HOST"), None);
    }

    #[test]
    fn a_failed_prerequisite_is_read_from_the_box_output() {
        let log = "bench: first: check 20261115-074045-6e62 failed (exit 1): not run (exit 79)";
        assert_eq!(
            failed_first(log),
            Some(("check", "20261115-074045-6e62", 1))
        );
        // as the client sees it while following, and in `status <id>`
        assert_eq!(
            failed_first(&format!("mcu-job: {log}")),
            Some(("check", "20261115-074045-6e62", 1))
        );
        assert_eq!(
            failed_first("first: check 20261115-074045-6e62 exit 1"),
            Some(("check", "20261115-074045-6e62", 1))
        );
        // a prerequisite that passed, or a line about something else
        assert_eq!(
            failed_first("first: check 20261115-074045-6e62 exit 0"),
            None
        );
        assert_eq!(
            failed_first("bench: waiting for 20261115-074045-6e62 (first)"),
            None
        );
    }

    #[test]
    fn a_failed_job_is_read_from_the_box_status() {
        let failed = parse_json(r#"{"id": "x", "state": "exit 1", "first": null}"#).unwrap();
        assert_eq!(status_failure(&failed), Some(1));
        let ok = parse_json(r#"{"id": "x", "state": "exit 0"}"#).unwrap();
        assert_eq!(status_failure(&ok), None);
        let running = parse_json(r#"{"id": "x", "state": "running"}"#).unwrap();
        assert_eq!(status_failure(&running), None);
        let req = r#"{"kind": "job", "name": "check", "params": {"branch": "fix/x"}}"#;
        assert_eq!(
            request_of(req),
            Some(("check".into(), vec![("branch".into(), "fix/x".into())]))
        );
    }

    #[test]
    fn why_asks_the_box_for_a_job_it_does_not_hold() {
        let dir = std::env::temp_dir().join(format!("helios-why-{}", std::process::id()));
        let path = dir.join("failures.jsonl");
        let _ = std::fs::remove_dir_all(&dir);
        let branch = [("branch".to_string(), "fix/x".to_string())];
        // the box says it failed: added, with the reason
        let lines = vec!["error: unused import".to_string()];
        let asked = why_in(&path, "20261115-1-aaaa", "a lint, fixed", |id| {
            Some(failure_entry(id, "check", &branch, 1, &lines, false))
        });
        assert_eq!(asked, Ok(0));
        let all = read_failures_in(&path);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0]["job"], "check");
        assert_eq!(all[0]["reason"], "a lint, fixed");
        assert_eq!(all[0]["errors"][0], "error: unused import");
        // known now: the box is not asked again
        let again = why_in(&path, "20261115-1-aaaa", "a lint, fixed again", |_| {
            panic!("asked the box for a job the file holds")
        });
        assert_eq!(again, Ok(0));
        assert_eq!(read_failures_in(&path)[0]["reason"], "a lint, fixed again");
        // the box knows of no such failure: refused, nothing added
        assert!(why_in(&path, "20261115-2-bbbb", "?", |_| None).is_err());
        assert_eq!(read_failures_in(&path).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
