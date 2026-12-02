//! `cargo xtask manifest check [FILE|-]`: the test manifest a pull request
//! into `devel` carries (docs/next.md, "For a change"). The tester runs the
//! jobs it lists on the bench box; this check refuses a manifest the box
//! would run wrong before anyone waits on it.
//!
//! The manifest is a block in the pull request's body:
//!
//! ```text
//! Tests:
//! - test-crate crate=helios-gui test=library_filter
//! - test-crate crate=helios-vault test=lib filter=albums_nest
//! - i18n-extract
//! Coverage: the drop rules on an album, a smart album and a set.
//! ```
//!
//! - `Tests:` starts the block; each following line `- <job> [key=value]…`
//!   is one bench-remote job, as `cargo xtask bench-remote <job> …` takes
//!   it. The block ends at a blank line or at the next `Word:` line.
//! - `Tests: none — <why>` declares a change with nothing to run (docs,
//!   a comment); the reason is required.
//! - `Coverage:` says in a sentence or two what the jobs prove. Required
//!   with jobs.
//! - A job must exist in `tools/bench/Benchfile` and carry its required
//!   parameters (`branch` excepted: the tester gives it).
//! - `filter=` names one test, or several joined by `+` (the Benchfile turns
//!   each `+` into a space, one filter per name). A comma or a space would
//!   make the box's filter match nothing, so the job would pass empty.
//! - `test-affected`, `test` and `--affected` are refused: a change tests
//!   its own part; the whole suite is `next`'s CI.
//! - A change that adds to a registry (a setting, a vault namespace, a
//!   command, a bus point) runs that registry's guard test (`guards.rs`):
//!   the check reads the diff from the base (`--base`, `origin/next` by
//!   default) to `--head` (`HEAD` by default) and fails on a guard the jobs
//!   do not run, printing the line to add. A wider job (the whole crate,
//!   the whole target, a shorter filter) counts.
//! - A `test=` naming a test target that builds only with a feature (a
//!   `[[test]]` with `required-features`, as `cargo metadata` lists it) is
//!   refused unless the job turns that feature on: cargo would skip or
//!   refuse the target, so the job would prove nothing. A job whose
//!   Benchfile command reads `${features…}` (`egui-pop-test`) takes
//!   `features=a+b`; one that does not (`test-crate`) cannot run it.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::Path;
use std::process::ExitCode;

pub const USAGE: &str = "manifest check [FILE|-] [--base REF] [--head REF]  (a pull request body; - or nothing reads stdin; the diff base..head, origin/next..HEAD by default, gives the registry guards it must run)";

/// The base the diff a manifest is checked against starts from.
pub const DEFAULT_BASE: &str = "origin/next";

/// One job of a manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub name: String,
    pub params: Vec<(String, String)>,
}

/// A manifest read from a pull request's body.
#[derive(Debug, PartialEq, Eq)]
pub enum Manifest {
    /// Jobs to run, with what they prove.
    Jobs { jobs: Vec<Job>, coverage: String },
    /// Nothing to run, and why.
    Nothing { why: String },
}

/// Jobs a change never asks for: they reach the whole suite.
const WIDE: [&str; 2] = ["test", "test-affected"];

/// The manifest in `body`, or every reason it is refused (`benchfile` is
/// `tools/bench/Benchfile`'s text, for the job names and their parameters).
pub fn parse(body: &str, benchfile: &str) -> Result<Manifest, Vec<String>> {
    let lines: Vec<&str> = body.lines().map(str::trim_end).collect();
    let Some(start) = lines
        .iter()
        .position(|l| l.trim_start().starts_with("Tests:"))
    else {
        return Err(vec![
            "no `Tests:` block: list the box jobs that prove the change, or `Tests: none — <why>`"
                .into(),
        ]);
    };
    let head = lines[start].trim_start()["Tests:".len()..].trim();
    let mut problems = Vec::new();
    if let Some(rest) = head.strip_prefix("none") {
        let why = rest
            .trim_start_matches(|c: char| c == '—' || c == '-' || c == ':' || c.is_whitespace());
        if why.is_empty() {
            return Err(vec![
                "`Tests: none` needs its reason: `Tests: none — <why>`".into(),
            ]);
        }
        return Ok(Manifest::Nothing {
            why: why.to_string(),
        });
    }
    if !head.is_empty() {
        problems.push(format!(
            "`Tests:` takes its jobs on the lines below it, not `{head}`"
        ));
    }
    let mut jobs = Vec::new();
    for line in &lines[start + 1..] {
        let t = line.trim();
        if t.is_empty() || is_header(t) {
            break;
        }
        let Some(item) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) else {
            problems.push(format!("`{t}`: a job line starts with `- `"));
            continue;
        };
        match job(item, benchfile) {
            Ok(j) => jobs.push(j),
            Err(e) => problems.extend(e),
        }
    }
    if jobs.is_empty() && problems.is_empty() {
        problems.push("`Tests:` lists no job (use `Tests: none — <why>` when nothing runs)".into());
    }
    let coverage = lines
        .iter()
        .find_map(|l| l.trim_start().strip_prefix("Coverage:"))
        .map_or("", str::trim);
    if coverage.is_empty() {
        problems.push("no `Coverage:` line: say in a sentence what the jobs prove".into());
    }
    if problems.is_empty() {
        Ok(Manifest::Jobs {
            jobs,
            coverage: coverage.to_string(),
        })
    } else {
        Err(problems)
    }
}

/// `Word:` at the start of a line: the next block of the body.
fn is_header(line: &str) -> bool {
    line.split_once(':').is_some_and(|(w, _)| {
        !w.is_empty() && !w.contains(' ') && w.chars().next().is_some_and(char::is_alphabetic)
    }) && !line.starts_with("- ")
}

fn job(item: &str, benchfile: &str) -> Result<Job, Vec<String>> {
    let mut words = item.split_whitespace();
    let name = words.next().unwrap_or("").to_string();
    let mut problems = Vec::new();
    if WIDE.contains(&name.as_str()) || item.contains("--affected") {
        return Err(vec![format!(
            "`{item}`: a change tests its own part (`test-crate`, `egui-pop-test`…), never the whole suite"
        )]);
    }
    if let Some(why) = crate::remote::unknown_job(&name, benchfile) {
        return Err(vec![format!("`{item}`: {why}")]);
    }
    let mut params = Vec::new();
    for w in words {
        let Some((k, v)) = w.split_once('=') else {
            problems.push(format!("`{item}`: `{w}` is not `key=value`"));
            continue;
        };
        if k == "filter" && v.contains([',', ' ']) {
            problems.push(format!(
                "`{item}`: `filter={v}` joins test names with a comma or a space, which selects none; join them with `+`"
            ));
        }
        if k == "branch" {
            problems.push(format!("`{item}`: no `branch=`, the tester gives it"));
        }
        params.push((k.to_string(), v.to_string()));
    }
    for need in crate::remote::required_params(benchfile, &name) {
        if !params.iter().any(|(k, _)| *k == need) {
            problems.push(format!("`{item}`: `{name}` needs `{need}=`"));
        }
    }
    if problems.is_empty() {
        Ok(Job { name, params })
    } else {
        Err(problems)
    }
}

/// The diff of a change: `git diff base...head` (from their merge base),
/// with no context lines.
pub fn diff(root: &Path, base: &str, head: &str) -> Result<String, String> {
    let out = std::process::Command::new("git")
        .args(["diff", "-U0", "--no-color", &format!("{base}...{head}")])
        .current_dir(root)
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// The problems of a valid manifest's jobs against a change's diff: one
/// per registry guard the change calls for and the jobs do not run.
pub fn guard_problems(manifest: &Manifest, diff: &str) -> Vec<String> {
    let jobs: &[Job] = match manifest {
        Manifest::Jobs { jobs, .. } => jobs,
        Manifest::Nothing { .. } => &[],
    };
    crate::guards::missing(jobs, diff)
        .iter()
        .map(|m| {
            format!(
                "the change adds {} ({}), so the manifest runs its registry guard; add:\n- {}",
                m.what,
                m.evidence,
                crate::guards::line(&m.job)
            )
        })
        .collect()
}

/// The features each test target needs to build, by crate then target:
/// the `[[test]]` entries with `required-features`.
pub type RequiredFeatures = BTreeMap<String, BTreeMap<String, Vec<String>>>;

/// [`RequiredFeatures`] from `cargo metadata --no-deps --format-version 1`.
pub fn required_features_from_metadata(json: &str) -> Result<RequiredFeatures, String> {
    let v: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("cargo metadata: {e}"))?;
    let mut out = RequiredFeatures::new();
    for p in v["packages"]
        .as_array()
        .ok_or("cargo metadata: no packages")?
    {
        let Some(name) = p["name"].as_str() else {
            continue;
        };
        for t in p["targets"].as_array().into_iter().flatten() {
            let is_test = t["kind"]
                .as_array()
                .is_some_and(|k| k.iter().any(|k| k == "test"));
            let features: Vec<String> = t["required-features"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|f| f.as_str().map(str::to_string))
                .collect();
            if let (true, false, Some(target)) = (is_test, features.is_empty(), t["name"].as_str())
            {
                out.entry(name.to_string())
                    .or_default()
                    .insert(target.to_string(), features);
            }
        }
    }
    Ok(out)
}

/// [`RequiredFeatures`] of the workspace at `root`.
pub fn required_features(root: &Path) -> Result<RequiredFeatures, String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let out = std::process::Command::new(cargo)
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .current_dir(root)
        .output()
        .map_err(|e| format!("cannot run cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "cargo metadata: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    required_features_from_metadata(&String::from_utf8_lossy(&out.stdout))
}

/// Whether `job`'s Benchfile command reads a `features` parameter.
fn takes_features(benchfile: &str, job: &str) -> bool {
    let head = format!("[jobs.{job}]");
    benchfile.find(&head).is_some_and(|start| {
        let rest = &benchfile[start + head.len()..];
        rest[..rest.find("\n[").unwrap_or(rest.len())].contains("${features")
    })
}

/// The problems of a valid manifest's jobs against the test targets that
/// need a feature: one per `test=` target whose features the job does not
/// turn on, naming them and saying how to turn them on, if the job can.
pub fn feature_problems(
    manifest: &Manifest,
    required: &RequiredFeatures,
    benchfile: &str,
) -> Vec<String> {
    let Manifest::Jobs { jobs, .. } = manifest else {
        return Vec::new();
    };
    let mut problems = Vec::new();
    for job in jobs {
        let param = |key: &str| {
            job.params
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.as_str())
        };
        let (Some(krate), Some(tests)) = (param("crate"), param("test")) else {
            continue;
        };
        let Some(targets) = required.get(krate) else {
            continue;
        };
        let given: Vec<&str> = param("features").unwrap_or("").split(['+', ',']).collect();
        let line = std::iter::once(job.name.clone())
            .chain(job.params.iter().map(|(k, v)| format!("{k}={v}")))
            .collect::<Vec<_>>()
            .join(" ");
        for test in tests.split('+') {
            let Some(needs) = targets.get(test) else {
                continue;
            };
            let missing: Vec<&str> = needs
                .iter()
                .map(String::as_str)
                .filter(|f| !given.contains(f))
                .collect();
            if missing.is_empty() {
                continue;
            }
            let named = missing
                .iter()
                .map(|f| format!("`{f}`"))
                .collect::<Vec<_>>()
                .join(", ");
            problems.push(if takes_features(benchfile, &job.name) {
                format!(
                    "`{line}`: the test target `{test}` of {krate} builds only with the feature {named}: add `features={}`",
                    needs.join("+")
                )
            } else {
                format!(
                    "`{line}`: the test target `{test}` of {krate} builds only with the feature {named}, and `{}` takes no `features=`: run it in a job that turns the feature on, or drop it",
                    job.name
                )
            });
        }
    }
    problems
}

/// The longest `about` the box takes for a job: one line of at most 120
/// characters (the box's `docs benchfile`). Over it, the box refuses the
/// whole Benchfile, but only when one is uploaded: a gate or a train whose
/// tested Benchfile differs from main's.
pub const ABOUT_MAX: usize = 120;

/// What the box would refuse in `benchfile` at upload, checked here so a
/// pull request learns it before a gate: each `[jobs.*]` needs an `about`
/// on one line of at most [`ABOUT_MAX`] characters.
pub fn benchfile_problems(benchfile: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let mut job: Option<(&str, bool)> = None;
    let close = |job: Option<(&str, bool)>, problems: &mut Vec<String>| {
        if let Some((name, false)) = job {
            problems.push(format!(
                "tools/bench/Benchfile: [jobs.{name}] has no `about`: the box refuses the Benchfile"
            ));
        }
    };
    for line in benchfile.lines() {
        let t = line.trim();
        if t.starts_with('[') && !t.starts_with("[[") && t.ends_with(']') {
            close(job.take(), &mut problems);
            job = t
                .strip_prefix("[jobs.")
                .and_then(|n| n.strip_suffix(']'))
                .filter(|n| !n.contains('.'))
                .map(|n| (n, false));
            continue;
        }
        let Some((name, seen)) = job.as_mut() else {
            continue;
        };
        let Some(value) = t
            .strip_prefix("about")
            .map(str::trim_start)
            .and_then(|r| r.strip_prefix('='))
            .map(str::trim)
        else {
            continue;
        };
        *seen = true;
        let Some(text) = Some(value)
            .filter(|v| !v.starts_with("\"\"\"") && !v.starts_with("'''"))
            .and_then(|v| v.strip_prefix('"'))
            .and_then(|v| v.strip_suffix('"'))
        else {
            problems.push(format!(
                "tools/bench/Benchfile: [jobs.{name}] about is not one quoted line: the box wants one line"
            ));
            continue;
        };
        let len = text.chars().count();
        if len > ABOUT_MAX {
            problems.push(format!(
                "tools/bench/Benchfile: [jobs.{name}] about is {len} characters, over the box's {ABOUT_MAX}: the box refuses the Benchfile when a gate uploads it"
            ));
        }
    }
    close(job, &mut problems);
    problems
}

pub fn run(root: &Path, args: &[&str]) -> Option<ExitCode> {
    let ["check", rest @ ..] = args else {
        return None;
    };
    let (mut source, mut base, mut head) = (None, DEFAULT_BASE, "HEAD");
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        match *a {
            "--base" => base = it.next()?,
            "--head" => head = it.next()?,
            "-" if source.is_none() => source = Some(None),
            f if source.is_none() && !f.starts_with("--") => source = Some(Some(f)),
            _ => return None,
        }
    }
    let body = match source.flatten() {
        None => {
            let mut s = String::new();
            if std::io::stdin().read_to_string(&mut s).is_err() {
                eprintln!("cannot read the manifest from stdin");
                return Some(ExitCode::from(2));
            }
            s
        }
        Some(f) => match std::fs::read_to_string(f) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("cannot read {f}: {e}");
                return Some(ExitCode::from(2));
            }
        },
    };
    let benchfile = std::fs::read_to_string(root.join("tools/bench/Benchfile")).unwrap_or_default();
    let refused = benchfile_problems(&benchfile);
    if !refused.is_empty() {
        for p in refused {
            eprintln!("{p}");
        }
        return Some(ExitCode::from(1));
    }
    let manifest = match parse(&body, &benchfile) {
        Ok(m) => m,
        Err(problems) => {
            for p in problems {
                eprintln!("{p}");
            }
            return Some(ExitCode::from(1));
        }
    };
    let mut guards = match diff(root, base, head) {
        Ok(d) => guard_problems(&manifest, &d),
        Err(e) => {
            eprintln!("registry guards not checked: no diff {base}...{head}: {e}");
            Vec::new()
        }
    };
    match required_features(root) {
        Ok(required) => guards.extend(feature_problems(&manifest, &required, &benchfile)),
        Err(e) => eprintln!("test target features not checked: {e}"),
    }
    if !guards.is_empty() {
        for p in guards {
            eprintln!("{p}");
        }
        return Some(ExitCode::from(1));
    }
    Some(match manifest {
        Manifest::Jobs { jobs, .. } => {
            println!("manifest OK: {} job(s)", jobs.len());
            ExitCode::SUCCESS
        }
        Manifest::Nothing { why } => {
            println!("manifest OK: nothing to run ({why})");
            ExitCode::SUCCESS
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BF: &str = "[jobs.test-crate]\ncommand = \"\"\"cargo test -p ${crate} ${test:+--test $test} ${filter:-} ${branch}\"\"\"\n[jobs.i18n-extract]\ncommand = \"\"\"x\"\"\"\n[jobs.test-affected]\ncommand = \"\"\"y\"\"\"\n[jobs.test]\ncommand = \"\"\"z\"\"\"\n";

    #[test]
    fn a_job_about_over_120_characters_is_refused_with_its_job_and_length() {
        let bf = |n: usize| {
            format!(
                "[jobs.long]\nabout = \"{}\"\ncommand = \"x\"\n",
                "é".repeat(n)
            )
        };
        assert_eq!(benchfile_problems(&bf(120)), Vec::<String>::new());
        let problems = benchfile_problems(&bf(121));
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("[jobs.long]"), "{}", problems[0]);
        assert!(problems[0].contains("121 characters"), "{}", problems[0]);
        // storage abouts are not jobs: the box does not limit them
        let storage = format!("[storage]\nt = {{ about = \"{}\" }}\n", "x".repeat(300));
        assert!(benchfile_problems(&storage).is_empty());
    }

    #[test]
    fn a_job_without_about_or_with_a_multiline_about_is_refused() {
        let problems =
            benchfile_problems("[jobs.a]\ncommand = \"x\"\n[jobs.b]\nabout = \"\"\"\nx\n\"\"\"\n");
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[0].contains("[jobs.a] has no `about`"));
        assert!(problems[1].contains("[jobs.b] about is not one quoted line"));
    }

    #[test]
    fn the_benchfile_fits_the_box_limits() {
        let bf = include_str!("../../tools/bench/Benchfile");
        assert_eq!(benchfile_problems(bf), Vec::<String>::new());
    }

    #[test]
    fn a_manifest_lists_its_jobs_and_what_they_prove() {
        let body = "Adds the thing.\n\nTests:\n- test-crate crate=helios-gui test=library_filter\n- test-crate crate=helios-vault test=lib filter=albums_nest\n- i18n-extract\nCoverage: the drop rules.\n";
        let Ok(Manifest::Jobs { jobs, coverage }) = parse(body, BF) else {
            panic!("{:?}", parse(body, BF))
        };
        assert_eq!(jobs.len(), 3);
        assert_eq!(jobs[1].params[2], ("filter".into(), "albums_nest".into()));
        assert_eq!(coverage, "the drop rules.");
    }

    #[test]
    fn nothing_to_run_needs_its_reason() {
        assert_eq!(
            parse("Tests: none — docs only\n", BF),
            Ok(Manifest::Nothing {
                why: "docs only".into()
            })
        );
        assert!(parse("Tests: none\n", BF).is_err());
    }

    #[test]
    fn several_tests_joined_by_plus_make_one_job() {
        let body =
            "Tests:\n- test-crate crate=x test=lib filter=a_test+another_test\nCoverage: y\n";
        let Ok(Manifest::Jobs { jobs, .. }) = parse(body, BF) else {
            panic!("refused: {:?}", parse(body, BF));
        };
        assert_eq!(
            jobs[0].params[2],
            ("filter".into(), "a_test+another_test".into())
        );
    }

    #[test]
    fn what_the_box_would_run_wrong_is_refused() {
        let refused = |body: &str| parse(body, BF).unwrap_err().join("\n");
        assert!(refused("no block here").contains("no `Tests:` block"));
        assert!(
            refused("Tests:\n- test-crate crate=x filter=a,b\nCoverage: y\n")
                .contains("join them with `+`")
        );
        assert!(
            refused("Tests:\n- test-affected\nCoverage: y\n").contains("never the whole suite")
        );
        assert!(refused("Tests:\n- test\nCoverage: y\n").contains("never the whole suite"));
        assert!(refused("Tests:\n- nope crate=x\nCoverage: y\n").contains("no job `nope`"));
        assert!(refused("Tests:\n- test-crate test=lib\nCoverage: y\n").contains("needs `crate=`"));
        assert!(
            refused("Tests:\n- test-crate crate=x branch=b\nCoverage: y\n")
                .contains("the tester gives it")
        );
        assert!(refused("Tests:\n- test-crate crate=x\n").contains("no `Coverage:`"));
        assert!(refused("Tests:\n\nCoverage: y\n").contains("lists no job"));
    }

    #[test]
    fn the_block_ends_at_a_blank_line_or_the_next_header() {
        let body = "Tests:\n- i18n-extract\nCoverage: strings.\n- test-crate crate=ignored\n";
        let Ok(Manifest::Jobs { jobs, .. }) = parse(body, BF) else {
            panic!()
        };
        assert_eq!(jobs.len(), 1);
    }

    #[test]
    fn a_test_target_that_needs_a_feature_is_refused_unless_the_job_turns_it_on() {
        let metadata = r#"{"packages":[{"name":"helios-node","targets":[
            {"name":"helios_node","kind":["lib"],"required-features":[]},
            {"name":"jobs","kind":["test"]},
            {"name":"stability","kind":["test"],"required-features":["stability"]}]}]}"#;
        let required = required_features_from_metadata(metadata).unwrap();
        assert_eq!(required["helios-node"].len(), 1);
        let bf = format!(
            "{BF}[jobs.featured]\ncommand = \"\"\"cargo test -p ${{crate}} --features ${{features:-}} ${{test:+--test $test}}\"\"\"\n"
        );
        let check = |line: &str| {
            let m = parse(&format!("Tests:\n- {line}\nCoverage: y\n"), &bf).unwrap();
            feature_problems(&m, &required, &bf)
        };
        let p = check("test-crate crate=helios-node test=lib+stability");
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(
            p[0].contains("`stability` of helios-node builds only with the feature `stability`"),
            "{}",
            p[0]
        );
        assert!(
            p[0].contains("`test-crate` takes no `features=`"),
            "{}",
            p[0]
        );
        let p = check("featured crate=helios-node test=stability");
        assert!(p[0].ends_with("add `features=stability`"), "{}", p[0]);
        assert!(
            check("featured crate=helios-node test=stability features=svg+stability").is_empty()
        );
        assert!(check("test-crate crate=helios-node test=lib+jobs").is_empty());
        assert!(check("test-crate crate=helios-node").is_empty());
        assert!(check("test-crate crate=other test=stability").is_empty());
    }

    #[test]
    fn the_workspace_test_targets_needing_a_feature_are_read() {
        let required = required_features(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        assert_eq!(required["helios-node"]["stability"], ["stability"]);
    }

    #[test]
    fn a_manifest_missing_a_registry_guard_is_refused_with_the_line_to_add() {
        let diff = "diff --git a/crates/helios-node/src/folder_scan.rs b/crates/helios-node/src/folder_scan.rs\n--- a/crates/helios-node/src/folder_scan.rs\n+++ b/crates/helios-node/src/folder_scan.rs\n@@ -1,0 +1 @@\n+pub const KNOWN: &str = \"library/scan/known\";\n";
        let narrow = parse(
            "Tests:\n- test-crate crate=helios-node test=lib filter=folder_scan\nCoverage: y\n",
            BF,
        )
        .unwrap();
        let problems = guard_problems(&narrow, diff);
        assert_eq!(problems.len(), 1);
        assert!(
            problems[0].ends_with("add:\n- test-crate crate=helios-vault test=lib filter=scope"),
            "{}",
            problems[0]
        );
        let none = parse("Tests: none — a constant\n", BF).unwrap();
        assert_eq!(guard_problems(&none, diff).len(), 1);
        let whole = parse("Tests:\n- test-crate crate=helios-vault\nCoverage: y\n", BF).unwrap();
        assert!(guard_problems(&whole, diff).is_empty());
        assert!(guard_problems(&narrow, "").is_empty());
    }
}
