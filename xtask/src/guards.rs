//! The registry guards a test manifest must carry (`manifest check`, and
//! the `gate` adds the ones a manifest misses).
//!
//! A registry is a list many features add to: the settings, the vault's
//! namespaces, the commands, the bus's points. Each has a guard test that
//! reads the whole list (every key declared once, every namespace given a
//! scope…). A narrow manifest whose filters skip that guard passes on the
//! box while `next` goes red: on 2026-11-30 three pull requests did so (a
//! setting without `filter=settings`, two vault namespaces without
//! `filter=scope`).
//!
//! [`GUARDS`] maps a trigger, a test on each line a change adds (with its
//! file), to the guard's job line. [`missing`] reads a diff and a
//! manifest's jobs and returns the guard lines the manifest lacks; a job
//! that runs a wider set (the whole crate, the whole target, a filter the
//! guard's names contain) counts as present.

use std::fmt::Write as _;
use std::path::Path;

use crate::manifest::{Job, param};

/// One registry and the test that guards it.
pub struct Guard {
    /// What a change adds that the guard reads, for the message.
    pub what: &'static str,
    /// The manifest line that runs the guard.
    pub job: &'static str,
    /// Whether a line added to a file (path from the repository's root,
    /// the line as the diff gives it, without its `+`) adds to the
    /// registry.
    fires: fn(&str, &str) -> bool,
}

/// The vault's namespace prefixes: the first word of every namespace and
/// family `helios_vault::scope::SCOPES` declares with a `/` (a test keeps
/// the two in step). A namespace of one word (`stacks`, `config`) is too
/// common a literal to match: the call that writes it ([`VAULT_CALLS`])
/// finds it.
pub const VAULT_PREFIXES: &[&str] = &[
    "calibration",
    "extract",
    "import",
    "journal",
    "library",
    "look",
    "node",
    "nodes",
    "shared",
    "storage",
    "workflow",
    "workshops",
];

/// The calls the vault's scope guard follows to find a namespace
/// (`namespaces_in_code` in `helios-vault`'s `scope.rs`).
const VAULT_CALLS: &[&str] = &["set_document(", "library_document(", "\"ns\": "];

/// The desktop's crates whose threads `helios-shell`'s `handback::WORKERS`
/// lists (its `WORKER_CRATES`; a test keeps the two in step).
pub const WORKER_CRATES: &[&str] = &["helios-gui", "helios-storage-ui", "helios-health"];

/// The registries and their guards.
pub const GUARDS: &[Guard] = &[
    Guard {
        what: "a setting",
        job: "test-crate crate=helios-node-core test=lib filter=settings",
        fires: adds_a_setting,
    },
    Guard {
        what: "a setting (its place in the settings form)",
        job: "test-crate crate=helios-gui test=lib filter=config::tests::every_setting_is_placed_once",
        fires: adds_a_setting,
    },
    Guard {
        what: "a vault namespace",
        job: "test-crate crate=helios-vault test=lib filter=scope",
        fires: names_a_vault_namespace,
    },
    Guard {
        what: "a node command",
        job: "test-crate crate=helios-node-core test=lib filter=a_schema_its_example_fits",
        fires: adds_a_node_core_command,
    },
    Guard {
        what: "a node verb",
        job: "test-crate crate=helios-node test=lib filter=commands::tests",
        fires: adds_a_node_verb,
    },
    Guard {
        what: "a desktop command",
        job: "test-crate crate=helios-gui test=lib filter=plugins::tests+destructive::tests+privacy::tests",
        fires: adds_a_desktop_command,
    },
    Guard {
        what: "a bus fact of helios-core",
        job: "test-crate crate=helios-core test=lib filter=bus::tests::the_core_tables_name_each_kind_once+legacy_kinds::tests::every_kind_this_crate_declares_has_its_old_name",
        fires: |path, line| path.starts_with("crates/helios-core/src/") && declares_a_point(line),
    },
    Guard {
        what: "a bus fact of the desktop",
        job: "test-crate crate=helios-gui test=lib filter=host::tests::every_kind_the_host_publishes_and_the_desktop_holds_is_declared_once",
        fires: |path, line| path.starts_with("crates/helios-gui/src/") && declares_a_point(line),
    },
    Guard {
        what: "a desktop thread",
        job: "test-crate crate=helios-shell test=lib filter=handback",
        fires: names_a_desktop_thread,
    },
    Guard {
        what: "a bus point",
        job: "test-crate crate=helios-gui test=it filter=bus_names::",
        fires: |path, line| rust_source(path) && declares_a_point(line),
    },
    Guard {
        what: "a change to the shell's per-pass followers",
        job: "test-crate crate=helios-gui test=it filter=shell_followers::",
        fires: touches_the_shell_followers,
    },
];

/// A Rust file, by its extension.
fn is_rust(path: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("rs"))
}

/// A crate's own sources (not its integration tests, not xtask).
fn rust_source(path: &str) -> bool {
    path.starts_with("crates/") && path.contains("/src/") && is_rust(path)
}

/// A `Setting { … }` entry, or a set of them added to the node's `SETS`.
fn adds_a_setting(path: &str, line: &str) -> bool {
    let t = line.trim();
    rust_source(path)
        && (t.starts_with("Setting {")
            || (path.ends_with("settings.rs") && t.contains("::SETTINGS,")))
}

/// A string literal that starts with a vault namespace prefix
/// (`"library/scan/known"`), or a call the scope guard follows.
fn names_a_vault_namespace(path: &str, line: &str) -> bool {
    if !rust_source(path) {
        return false;
    }
    if VAULT_CALLS.iter().any(|c| line.contains(c)) {
        return true;
    }
    line.split('"').skip(1).step_by(2).any(|lit| {
        lit.split_once('/')
            .is_some_and(|(head, _)| VAULT_PREFIXES.contains(&head))
    })
}

/// A command id (`library.edit.save`): words of letters, digits and `_`
/// joined by dots, starting with a lowercase letter.
fn is_id(text: &str) -> bool {
    text.contains('.')
        && text.starts_with(|c: char| c.is_ascii_lowercase())
        && !text.ends_with('.')
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')
}

/// A command declared: a `CommandSpec`, a spec built by a helper
/// (`spec(GRANT_SET, …)`, `library("library.x", …)`), or a quoted command
/// id (an `IDS` entry, the constant that names a command).
fn declares_a_command(line: &str) -> bool {
    let t = line.trim();
    if t.starts_with("//") {
        return false;
    }
    line.contains("CommandSpec::new(")
        || t.starts_with("spec(")
        || t.starts_with("library(")
        || line.split('"').skip(1).step_by(2).any(is_id)
}

/// The files of `helios-node-core` whose command lists its schema guards
/// read (`every_…_declared_once_with_a_schema_its_example_fits`).
fn adds_a_node_core_command(path: &str, line: &str) -> bool {
    let Some(file) = path.strip_prefix("crates/helios-node-core/src/") else {
        return false;
    };
    let listed = [
        "library.rs",
        "nodes.rs",
        "workshops.rs",
        "enrol.rs",
        "calibrate.rs",
        "trees.rs",
    ]
    .contains(&file)
        || file.starts_with("calibrate/");
    listed && declares_a_command(line)
}

/// Where the node's verbs are declared, as `affected` lists them for
/// `helios-node`'s `commands::tests`.
fn adds_a_node_verb(path: &str, line: &str) -> bool {
    is_rust(path)
        && crate::affected::UNIT_GUARDS
            .iter()
            .filter(|(_, krate, _)| *krate == "helios-node")
            .flat_map(|(paths, ..)| paths.iter())
            .any(|p| path.starts_with(p))
        && declares_a_command(line)
}

/// A command's English title: every desktop command has one.
fn adds_a_desktop_command(path: &str, line: &str) -> bool {
    path == "i18n/en/commands.ftl" && line.starts_with("command-")
}

/// A thread named in one of the desktop's crates ([`WORKER_CRATES`]): a
/// `thread::Builder` or its `.name(…)`, which `handback::WORKERS` must
/// list (the guard lives in `helios-shell`, outside the crate a gui-only
/// manifest runs).
fn names_a_desktop_thread(path: &str, line: &str) -> bool {
    let t = line.trim();
    rust_source(path)
        && WORKER_CRATES
            .iter()
            .any(|c| path.starts_with(&format!("crates/{c}/src/")))
        && !t.starts_with("//")
        && (t.contains("thread::Builder::new()") || t.starts_with(".name("))
}

/// A line added to the shell's source, or to the followers' own list.
/// `it shell_followers` scans `Shell::ui` by name, so any follower renamed,
/// added or moved, wherever it is declared, changes a call in `shell.rs`.
/// On 2026-12-05 #971 renamed `focus.preview.follow`, its manifest skipped
/// that guard, and `next` went red (fixed by #976).
fn touches_the_shell_followers(path: &str, line: &str) -> bool {
    (path == "crates/helios-gui/src/shell.rs"
        || path == "crates/helios-gui/tests/it/shell_followers.rs")
        && !line.trim().is_empty()
}

/// A bus point or fact declared.
fn declares_a_point(line: &str) -> bool {
    line.contains("FactDecl::") || line.contains("PointDecl::") || line.contains("PointDecl {")
}

/// Each line a unified diff adds, with its file: `(path, line)`.
pub fn added_lines(diff: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut file = String::new();
    for line in diff.lines() {
        if let Some(p) = line.strip_prefix("+++ ") {
            file = p.strip_prefix("b/").unwrap_or(p).to_string();
        } else if line.starts_with("diff --git ") {
            file.clear();
        } else if let Some(added) = line.strip_prefix('+')
            && !file.is_empty()
            && file != "/dev/null"
        {
            out.push((file.clone(), added.to_string()));
        }
    }
    out
}

/// The guards a diff triggers, each with the first line that did it
/// (`path: line`).
pub fn triggered(diff: &str) -> Vec<(&'static Guard, String)> {
    let added = added_lines(diff);
    GUARDS
        .iter()
        .filter_map(|g| {
            added
                .iter()
                .find(|(p, l)| (g.fires)(p, l))
                .map(|(p, l)| (g, format!("{p}: {}", l.trim())))
        })
        .collect()
}

/// A job line (`test-crate crate=x test=lib filter=a+b`) as a [`Job`].
pub fn parse_line(line: &str) -> Job {
    let mut words = line.split_whitespace();
    let name = words.next().unwrap_or("").to_string();
    let params = words
        .filter_map(|w| w.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    Job { name, params }
}

/// A filter as the box reads it: `@` is `::`.
fn filters(job: &Job) -> Vec<String> {
    param(job, "filter")
        .map(|f| {
            f.split('+')
                .filter(|f| !f.is_empty())
                .map(|f| f.replace('@', "::"))
                .collect()
        })
        .unwrap_or_default()
}

/// The part of `guard` the manifest's `jobs` do not run: `None` when it is
/// covered. A `test-crate` job of the same crate covers it when it runs
/// the guard's target (no `test=`, or `test=` naming it) and either has no
/// filter or has, for each of the guard's filters, one the guard's name
/// contains (a shorter filter selects more). The part left keeps the
/// filters nobody covers.
pub fn uncovered(guard: &Job, jobs: &[Job]) -> Option<Job> {
    if guard.name != "test-crate" {
        return (!jobs
            .iter()
            .any(|j| j.name == guard.name && j.params == guard.params))
        .then(|| Job {
            name: guard.name.clone(),
            params: guard.params.clone(),
        });
    }
    let krate = param(guard, "crate");
    let target = param(guard, "test");
    let runs: Vec<&Job> = jobs
        .iter()
        .filter(|j| j.name == "test-crate" && param(j, "crate") == krate)
        .filter(|j| match (param(j, "test"), target) {
            (None, _) => true,
            (Some(_), None) => false,
            (Some(ts), Some(t)) => ts.split('+').any(|x| x == t),
        })
        .collect();
    let wanted = filters(guard);
    if runs.iter().any(|j| filters(j).is_empty()) {
        return None;
    }
    if wanted.is_empty() {
        // a whole target: only a run without a filter covers it
        return Some(clone(guard));
    }
    let left: Vec<String> = wanted
        .into_iter()
        .filter(|g| {
            !runs
                .iter()
                .any(|j| filters(j).iter().any(|f| g.contains(f.as_str())))
        })
        .collect();
    if left.is_empty() {
        return None;
    }
    let mut job = clone(guard);
    for (k, v) in &mut job.params {
        if k == "filter" {
            *v = left.join("+");
        }
    }
    Some(job)
}

fn clone(job: &Job) -> Job {
    Job {
        name: job.name.clone(),
        params: job.params.clone(),
    }
}

/// A job as a manifest line.
pub fn line(job: &Job) -> String {
    let mut s = job.name.clone();
    for (k, v) in &job.params {
        let _ = write!(s, " {k}={v}");
    }
    s
}

/// A guard a manifest lacks: the line to add, and why.
#[derive(Debug, PartialEq, Eq)]
pub struct Missing {
    pub job: Job,
    pub what: &'static str,
    pub evidence: String,
}

/// The guards `diff` triggers that `jobs` do not run. Two guards that land
/// on the same line are given once.
pub fn missing(jobs: &[Job], diff: &str) -> Vec<Missing> {
    let mut out: Vec<Missing> = Vec::new();
    for (guard, evidence) in triggered(diff) {
        if let Some(job) = uncovered(&parse_line(guard.job), jobs)
            && !out.iter().any(|m| m.job == job)
        {
            out.push(Missing {
                job,
                what: guard.what,
                evidence,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diff(path: &str, added: &[&str]) -> String {
        let mut d = format!(
            "diff --git a/{path} b/{path}\nindex 1..2 100644\n--- a/{path}\n+++ b/{path}\n@@ -1,0 +1,{} @@\n",
            added.len()
        );
        for l in added {
            let _ = writeln!(d, "+{l}");
        }
        d
    }

    fn jobs(lines: &[&str]) -> Vec<Job> {
        lines.iter().map(|l| parse_line(l)).collect()
    }

    fn missing_lines(manifest: &[&str], diff: &str) -> Vec<String> {
        missing(&jobs(manifest), diff)
            .iter()
            .map(|m| line(&m.job))
            .collect()
    }

    #[test]
    fn a_setting_triggers_the_settings_guards() {
        // #743's line, in the node's own set
        let d = diff(
            "crates/helios-node-core/src/settings/declared.rs",
            &["    Setting {", "        key: crate::shared::CACHE_MAX,"],
        );
        assert_eq!(
            missing_lines(
                &["test-crate crate=helios-node-core test=lib filter=shared"],
                &d
            ),
            [
                "test-crate crate=helios-node-core test=lib filter=settings",
                "test-crate crate=helios-gui test=lib filter=config::tests::every_setting_is_placed_once",
            ]
        );
        // a new set in SETS
        let d = diff(
            "crates/helios-node-core/src/settings.rs",
            &["    helios_export::settings::SETTINGS,"],
        );
        assert_eq!(triggered(&d).len(), 2);
    }

    #[test]
    fn a_vault_namespace_literal_or_call_triggers_the_scope_guard() {
        const SCOPE: &str = "test-crate crate=helios-vault test=lib filter=scope";
        // #721: a literal with its prefix
        let d = diff(
            "crates/helios-library/src/vfolders.rs",
            &["pub const MIGRATED_NS: &str = \"library/vfolders/state\";"],
        );
        assert_eq!(missing_lines(&[], &d), [SCOPE]);
        // #735: a library document named without its prefix, by the call
        let d = diff(
            "crates/helios-node/src/folder_scan.rs",
            &["        match self.importer.vault().library_document(KNOWN, &key) {"],
        );
        assert_eq!(missing_lines(&[], &d), [SCOPE]);
        // a namespace of one word (`stacks`, `config`…) is too common a
        // literal: it is found by the call that writes it
        let d = diff(
            "crates/helios-vault/src/stacks.rs",
            &["    self.set_document(\"stacks\", &key, doc)"],
        );
        assert_eq!(missing_lines(&[], &d), [SCOPE]);
        // a prefix that is no namespace's, or a path in a comment
        let d = diff(
            "crates/helios-gui/src/x.rs",
            &[
                "let p = \"photos/2026\";",
                "/// the `library/trash` namespace",
            ],
        );
        assert!(triggered(&d).is_empty());
    }

    #[test]
    fn commands_and_bus_points_trigger_their_guards() {
        let d = diff(
            "crates/helios-node-core/src/library.rs",
            &["    \"library.vfolders.add\","],
        );
        let got: Vec<&str> = triggered(&d).iter().map(|(g, _)| g.job).collect();
        assert_eq!(
            got,
            [
                "test-crate crate=helios-node-core test=lib filter=a_schema_its_example_fits",
                "test-crate crate=helios-node test=lib filter=commands::tests",
            ]
        );
        // #771: the constant that names a command, and its spec
        for added in [
            "pub const GRANT_SET: &str = \"nodes.grant.set\";",
            "        spec(GRANT_SET, \"Grant a known node this node's private data\")",
        ] {
            let d = diff("crates/helios-node-core/src/nodes.rs", &[added]);
            assert_eq!(
                triggered(&d)[0].0.job,
                "test-crate crate=helios-node-core test=lib filter=a_schema_its_example_fits",
                "{added}"
            );
        }
        // a doc comment naming a command declares nothing
        let d = diff(
            "crates/helios-node-core/src/nodes.rs",
            &["//! - `nodes.grant.set` (`id`) grants \"nodes.x\""],
        );
        assert!(triggered(&d).is_empty());
        let d = diff(
            "i18n/en/commands.ftl",
            &["command-library-vfolders-add =", "    .title = Add"],
        );
        assert_eq!(triggered(&d)[0].0.what, "a desktop command");
        let d = diff(
            "crates/helios-gui/src/host.rs",
            &["        FactDecl::json(\"helios.gui.x\", DATA, \"X\"),"],
        );
        let got: Vec<&str> = triggered(&d).iter().map(|(g, _)| g.what).collect();
        assert_eq!(got, ["a bus fact of the desktop", "a bus point"]);
    }

    #[test]
    fn a_shell_change_triggers_the_followers_guard() {
        // #971's line: a follower renamed in `Shell::ui`
        let d = diff(
            "crates/helios-gui/src/shell.rs",
            &["        self.focus.darkroom.preview.follow(ui.ctx());", ""],
        );
        let got: Vec<&str> = triggered(&d).iter().map(|(g, _)| g.job).collect();
        assert_eq!(
            got,
            ["test-crate crate=helios-gui test=it filter=shell_followers::"]
        );
        let d = diff(
            "crates/helios-gui/tests/it/shell_followers.rs",
            &["    (\"follow_x\", \"stays: pixels\"),"],
        );
        assert_eq!(triggered(&d).len(), 1);
        // the whole `it` suite covers it; a blank line or another shell file
        // triggers nothing
        assert!(
            missing_lines(
                &["test-crate crate=helios-gui test=it"],
                &diff("crates/helios-gui/src/shell.rs", &["let x = 1;"])
            )
            .is_empty()
        );
        assert!(triggered(&diff("crates/helios-gui/src/shell.rs", &["   "])).is_empty());
        assert!(
            triggered(&diff(
                "crates/helios-gui/src/shell/import.rs",
                &["let x = 1;"]
            ))
            .is_empty()
        );
    }

    #[test]
    fn unrelated_code_triggers_nothing() {
        let d = diff(
            "crates/helios-gui/src/viewport.rs",
            &[
                "    let zoom = self.zoom * 2.0;",
                "    ui.label(\"library.title\");",
                "    // a Setting { … } in a comment",
            ],
        ) + &diff("xtask/src/guards.rs", &["\"library/x\" Setting {"])
            + &diff(
                "crates/helios-gui/tests/it/x.rs",
                &["FactDecl::json(\"x\")"],
            );
        assert!(
            triggered(&d).is_empty(),
            "{:?}",
            triggered(&d).iter().map(|t| &t.1).collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_wider_job_covers_a_guard() {
        let d = diff(
            "crates/helios-library/src/x.rs",
            &["const NS: &str = \"library/x\";"],
        );
        for covered in [
            "test-crate crate=helios-vault",
            "test-crate crate=helios-vault test=lib",
            "test-crate crate=helios-vault test=lib+it",
            "test-crate crate=helios-vault test=lib filter=albums+sco",
        ] {
            assert!(missing_lines(&[covered], &d).is_empty(), "{covered}");
        }
        for not in [
            "test-crate crate=helios-vault test=it",
            "test-crate crate=helios-vault test=lib filter=albums",
            "test-crate crate=helios-vault test=lib filter=scope_of_a_table",
            // longer than the guard's filter: not known to select it
            "test-crate crate=helios-vault test=lib filter=scope::tests",
            "test-crate crate=helios-library",
        ] {
            assert_eq!(missing_lines(&[not], &d).len(), 1, "{not}");
        }
        // #771: the module's tests cover the placement guard, the whole
        // node-core crate covers its settings guard
        let d = diff(
            "crates/helios-node-core/src/settings/declared.rs",
            &["    Setting {"],
        );
        assert!(
            missing_lines(
                &[
                    "test-crate crate=helios-node-core",
                    "test-crate crate=helios-gui test=lib filter=config::tests+plugins::tests",
                ],
                &d
            )
            .is_empty()
        );
        // a guard of several filters keeps only the ones not run
        let d = diff("i18n/en/commands.ftl", &["command-x-y ="]);
        assert_eq!(
            missing_lines(
                &["test-crate crate=helios-gui test=lib filter=plugins::tests+privacy"],
                &d
            ),
            ["test-crate crate=helios-gui test=lib filter=destructive::tests"]
        );
        assert!(
            missing_lines(
                &["test-crate crate=helios-gui test=lib filter=plugins@tests+destructive+privacy"],
                &d
            )
            .is_empty()
        );
    }

    #[test]
    fn every_guard_line_is_a_valid_manifest_line() {
        let benchfile = std::fs::read_to_string(crate::root().join("tools/bench/Benchfile"))
            .expect("the Benchfile");
        for g in GUARDS {
            let body = format!("Tests:\n- {}\nCoverage: x.\n", g.job);
            assert!(
                crate::manifest::parse(&body, &benchfile).is_ok(),
                "{}: {:?}",
                g.job,
                crate::manifest::parse(&body, &benchfile)
            );
        }
    }

    #[test]
    fn every_guard_filter_matches_a_test() {
        // a guard whose filter matches nothing makes the box run no test
        // (nextest exits 4): it guards nothing
        let root = crate::root();
        for g in GUARDS {
            let job = parse_line(g.job);
            let param = |k: &str| {
                job.params
                    .iter()
                    .find(|(key, _)| key == k)
                    .map(|(_, v)| v.clone())
            };
            let krate = param("crate").expect("a guard names its crate");
            let Some(filter) = param("filter") else {
                continue;
            };
            let dir = crate::gate::crate_dir(&root, &krate).expect("the guard's crate");
            let dead =
                crate::test_scan::dead_filters(&root.join(dir), param("test").as_deref(), &filter);
            assert!(dead.is_empty(), "{}: {dead:?} match no test", g.job);
        }
    }

    #[test]
    fn a_named_desktop_thread_triggers_the_handback_guard() {
        // #848's line: a new render thread in helios-gui
        let d = diff(
            "crates/helios-gui/src/head_render.rs",
            &[
                "    std::thread::Builder::new()",
                "        .name(\"helios-version-render\".into())",
            ],
        );
        assert_eq!(
            missing_lines(&["test-crate crate=helios-gui test=it filter=versions"], &d),
            ["test-crate crate=helios-shell test=lib filter=handback"]
        );
        assert!(missing_lines(&["test-crate crate=helios-shell test=lib"], &d).is_empty());
        // a thread outside the desktop's crates, or a comment, is not listed
        let node = diff(
            "crates/helios-node/src/serve.rs",
            &["    std::thread::Builder::new()"],
        );
        assert!(missing_lines(&[], &node).is_empty());
        let comment = diff("crates/helios-health/src/lib.rs", &["    // .name(\"x\")"]);
        assert!(missing_lines(&[], &comment).is_empty());
    }

    #[test]
    fn the_worker_crates_follow_the_handback_list() {
        let handback =
            std::fs::read_to_string(crate::root().join("crates/helios-shell/src/handback.rs"))
                .expect("handback.rs");
        let line = handback
            .lines()
            .find(|l| l.starts_with("pub const WORKER_CRATES"))
            .expect("WORKER_CRATES in handback.rs");
        let theirs: Vec<&str> = line.split('"').skip(1).step_by(2).collect();
        assert_eq!(theirs, WORKER_CRATES, "update WORKER_CRATES to handback's");
    }

    #[test]
    fn the_vault_prefixes_follow_the_scopes() {
        // every namespace and family the vault declares starts with one
        let scope = std::fs::read_to_string(crate::root().join("crates/helios-vault/src/scope.rs"))
            .expect("scope.rs");
        let mut seen = std::collections::BTreeSet::new();
        let mut rest = scope.as_str();
        while let Some(at) = rest.find(['n', 'f']) {
            rest = &rest[at..];
            let call = ["ns(", "family("].iter().find(|c| rest.starts_with(**c));
            if let Some(c) = call {
                let arg = rest[c.len()..].trim_start();
                if let Some(lit) = arg.strip_prefix('"')
                    && let Some((name, _)) = lit.split_once('"')
                {
                    // a namespace of one word is found by its call only
                    if let Some((head, _)) = name.split_once('/') {
                        seen.insert(head.to_string());
                    }
                }
            }
            rest = &rest[1..];
        }
        assert!(seen.contains("library"), "{seen:?}");
        let ours: std::collections::BTreeSet<String> =
            VAULT_PREFIXES.iter().map(|p| (*p).to_string()).collect();
        assert_eq!(seen, ours, "update VAULT_PREFIXES to SCOPES' prefixes");
    }
}
