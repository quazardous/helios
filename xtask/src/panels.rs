//! The panel ratchet, part of `cargo xtask check`: panels display only; the
//! data come from services, modules and tools (`docs/design/bus-tiers.md`).
//!
//! The guard reads the desktop's panel and window files ([`PANEL_FILES`])
//! and finds business logic in them ([`PATTERNS`]): talk to a node (its
//! listener table, runner, relays, client, a command call), the vault or
//! the persistence layer, SQL, a thread or a channel the panel owns, an
//! ask the host's pass drains (`pub fn take_*`, outside the bus), and trees or
//! counts built over the whole library while drawing. Test code, comments
//! and string literals are not code. The mask editor is left out: its
//! `take_*` hand the viewport a pointer gesture, view state between two
//! views.
//!
//! Today's offenders are listed in `xtask/allow/panels.toml`, one line
//! each: the gap of the analysis it belongs to (G1 to G7, in the design
//! document), the file, what matched and how many lines match. The list
//! only shrinks:
//! - a match not listed, or more lines than listed, fails: move the work
//!   to a service instead;
//! - fewer lines than listed fails too, so the count is lowered, and a
//!   listed match no longer found fails until its line is removed.
//!
//! A `pub fn take_*` ask is listed by its full name, so each ask moved onto
//! the bus removes its own line.
//!
//! `cargo xtask panels` prints today's matches in the list's format.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use crate::vault_access::{exempt_test_path, strip_comments_and_strings, strip_tests};

pub const USAGE: &str = "panels [--check]";

/// The allow-list, relative to the workspace root.
pub const ALLOW_LIST: &str = "xtask/allow/panels.toml";

/// The desktop's sources.
const GUI_SRC: &str = "crates/helios-gui/src";

/// The panel and window files, relative to [`GUI_SRC`]: a file, or a
/// folder ending in `/`.
pub const PANEL_FILES: &[&str] = &[
    // The Library: results, filters, explore, details, compare.
    "library.rs",
    "library/",
    "library_views.rs",
    "shell/library_focus.rs",
    // The workbench's other panels.
    "activity.rs",
    "shell/activity_focus.rs",
    "comparison.rs",
    "decisions.rs",
    "duplicates.rs",
    "graph.rs",
    "log_panel.rs",
    "modules.rs",
    "navigator.rs",
    "params.rs",
    "photo_panels.rs",
    "queue.rs",
    "scopes.rs",
    "stack_review.rs",
    "workflow_queue.rs",
    "workshops.rs",
    "workshops/",
    "workshop_run.rs",
    "workshop_run/",
    // The import window.
    "shell/import_window.rs",
    "shell/import_window/",
];

/// What the guard finds, matched against code, and why it is business
/// logic. A pattern that starts with an identifier character matches at
/// the start of an identifier only; one that ends in `_` takes the rest of
/// the identifier as what matched (`pub fn take_folders_wanted`).
pub const PATTERNS: &[(&str, &str)] = &[
    ("NodeEvents", "a node listener table"),
    ("NodeRunner", "a node command runner"),
    ("Relays", "node relays"),
    ("helios_inspect::", "the node's client"),
    ("helios_node::", "the node"),
    (".call(", "a node command call"),
    ("Vault", "the vault"),
    ("vault", "the vault"),
    ("persist::", "the persistence layer"),
    ("rusqlite", "SQL"),
    (".prepare(", "SQL"),
    ("query_row(", "SQL"),
    ("thread::Builder", "a thread the panel owns"),
    ("thread::spawn", "a thread the panel owns"),
    ("mpsc::", "a channel the panel owns"),
    (
        "pub fn take_",
        "an ask the host's pass drains, outside the bus",
    ),
    ("path_tree::", "a tree built while drawing"),
    ("node_tree(", "the folder tree built while drawing"),
    ("date_nodes(", "the date tree built while drawing"),
    ("dates_passing(", "counts over the library while drawing"),
    ("vfolders_passing(", "counts over the library while drawing"),
    ("helios_load::Kind", "a render decision"),
];

/// The gaps of the analysis an entry may name.
const GAPS: &[&str] = &["G1", "G2", "G3", "G4", "G5", "G6", "G7"];

/// One allow-list entry: `["G1", "<file>", "<match>", <lines>],`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Allowed {
    pub gap: String,
    pub path: String,
    pub what: String,
    pub lines: usize,
}

/// Runs `cargo xtask panels [--check]`.
pub fn run(root: &Path, args: &[&str]) -> Option<ExitCode> {
    match args {
        [] => {
            for ((path, what), lines) in count(&scan_all(root)) {
                println!("  [\"G?\", \"{path}\", \"{what}\", {lines}],");
            }
            Some(ExitCode::SUCCESS)
        }
        ["--check"] => {
            let problems = problems(root);
            if problems.is_empty() {
                println!("panels: no new business logic in panel code");
                Some(ExitCode::SUCCESS)
            } else {
                Some(crate::fail(&problems))
            }
        }
        _ => None,
    }
}

/// The guard over the workspace at `root`.
pub fn problems(root: &Path) -> Vec<String> {
    let allow = match std::fs::read_to_string(root.join(ALLOW_LIST)) {
        Ok(text) => match parse_allow_list(&text) {
            Ok(list) => list,
            Err(e) => return vec![format!("{ALLOW_LIST}: {e}")],
        },
        Err(e) => return vec![format!("{ALLOW_LIST}: {e}")],
    };
    judge(&count(&scan_all(root)), &allow)
}

/// One match: file (relative to the root, `/`-separated), line, what.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub path: String,
    pub line: usize,
    pub what: String,
}

/// Every match in the panel files under `root`.
fn scan_all(root: &Path) -> Vec<Hit> {
    let src = root.join(GUI_SRC);
    let mut files = Vec::new();
    crate::vault_access::walk(&src, &mut files);
    files.sort();
    let mut hits = Vec::new();
    for file in files {
        let rel = file
            .strip_prefix(root)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        let Some(inner) = rel.strip_prefix(GUI_SRC).map(|r| r.trim_start_matches('/')) else {
            continue;
        };
        if !is_panel(inner) || exempt_test_path(&rel) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        hits.extend(scan(&rel, &text));
    }
    hits
}

/// Whether a path relative to the desktop's sources is a panel file.
pub fn is_panel(inner: &str) -> bool {
    PANEL_FILES.iter().any(|p| {
        if p.ends_with('/') {
            inner.starts_with(p)
        } else {
            inner == *p
        }
    })
}

/// The matches in one file, test code excepted; one per pattern and line.
pub fn scan(rel: &str, text: &str) -> Vec<Hit> {
    let code = strip_tests(&strip_comments_and_strings(text));
    let mut hits = Vec::new();
    for (i, line) in code.lines().enumerate() {
        for (pattern, _) in PATTERNS {
            let mut seen = Vec::new();
            for what in matches(line, pattern) {
                if !seen.contains(&what) {
                    seen.push(what.clone());
                    hits.push(Hit {
                        path: rel.to_string(),
                        line: i + 1,
                        what,
                    });
                }
            }
        }
    }
    hits
}

/// What `pattern` matches in `line`.
fn matches(line: &str, pattern: &str) -> Vec<String> {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let starts_ident = pattern.chars().next().is_some_and(ident);
    let ends_ident = pattern.chars().next_back().is_some_and(ident);
    line.match_indices(pattern)
        .filter(|(at, _)| !starts_ident || !line[..*at].chars().next_back().is_some_and(ident))
        .filter_map(|(at, _)| {
            let after = &line[at + pattern.len()..];
            if pattern.ends_with('_') {
                // The rest of the identifier names it.
                let rest: String = after.chars().take_while(|&c| ident(c)).collect();
                Some(format!("{pattern}{rest}"))
            } else if ends_ident && after.chars().next().is_some_and(ident) {
                // A longer identifier (`vaults`, `NodeEventsTable`) is not it.
                None
            } else {
                Some(pattern.to_string())
            }
        })
        .collect()
}

/// The matching lines per file and match.
fn count(hits: &[Hit]) -> BTreeMap<(String, String), usize> {
    let mut counts = BTreeMap::new();
    for h in hits {
        *counts.entry((h.path.clone(), h.what.clone())).or_default() += 1;
    }
    counts
}

/// Today's matches against the list.
pub fn judge(counts: &BTreeMap<(String, String), usize>, allow: &[Allowed]) -> Vec<String> {
    let mut problems = Vec::new();
    for ((path, what), &lines) in counts {
        let why = PATTERNS
            .iter()
            .find(|(p, _)| what.starts_with(p))
            .map_or("", |(_, why)| why);
        match allow.iter().find(|a| &a.path == path && &a.what == what) {
            None => problems.push(format!(
                "{path}: `{what}` ({why}) in panel code: move it to a service, a module or a tool (docs/design/bus-tiers.md)"
            )),
            Some(a) if lines > a.lines => problems.push(format!(
                "{path}: `{what}` ({why}) on {lines} lines, {ALLOW_LIST} allows {}: move the new one to a service (docs/design/bus-tiers.md)",
                a.lines
            )),
            Some(a) if lines < a.lines => problems.push(format!(
                "{ALLOW_LIST}: `{path}` `{what}` is on {lines} lines now, not {}: lower its count",
                a.lines
            )),
            Some(_) => {}
        }
    }
    for a in allow {
        if !counts.contains_key(&(a.path.clone(), a.what.clone())) {
            problems.push(format!(
                "{ALLOW_LIST}: `{}` no longer holds `{}`: remove its line",
                a.path, a.what
            ));
        }
    }
    problems
}

/// Reads the list: one `["<gap>", "<file>", "<match>", <lines>],` per line
/// inside `allow = [ … ]`; `#` comments.
pub fn parse_allow_list(text: &str) -> Result<Vec<Allowed>, String> {
    let mut list: Vec<Allowed> = Vec::new();
    for (n, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line == "allow = [" || line == "]" {
            continue;
        }
        let bad = || {
            format!(
                "line {}: expected `[\"G1\", \"<file>\", \"<match>\", <lines>],`",
                n + 1
            )
        };
        let inner = line
            .strip_suffix(',')
            .unwrap_or(line)
            .strip_prefix('[')
            .and_then(|l| l.strip_suffix(']'))
            .ok_or_else(bad)?;
        let parts: Vec<&str> = inner.split('"').collect();
        // `["G1", "file", "what", 3]` splits into
        // ["", G1, ", ", file, ", ", what, ", 3"].
        let [_, gap, _, path, _, what, tail] = parts[..] else {
            return Err(bad());
        };
        let lines: usize = tail
            .trim()
            .strip_prefix(',')
            .map(str::trim)
            .and_then(|t| t.parse().ok())
            .ok_or_else(bad)?;
        if !GAPS.contains(&gap) {
            return Err(format!("line {}: `{gap}` is not a gap (G1 to G7)", n + 1));
        }
        if lines == 0 {
            return Err(format!("line {}: a count of 0: remove the line", n + 1));
        }
        if list.iter().any(|a| a.path == path && a.what == what) {
            return Err(format!("line {}: `{path}` `{what}` is listed twice", n + 1));
        }
        list.push(Allowed {
            gap: gap.to_string(),
            path: path.to_string(),
            what: what.to_string(),
            lines,
        });
    }
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(rel: &str, text: &str) -> BTreeMap<(String, String), usize> {
        count(&scan(rel, text))
    }

    const FILE: &str = "crates/helios-gui/src/library.rs";

    #[test]
    fn an_ask_is_named_by_its_function_and_tests_comments_and_strings_are_not_code() {
        let text = "\
pub fn take_folders_wanted(&mut self) -> bool { true }
// pub fn take_old(&self) {}
fn take_private() {}
fn show() { let _ = \"NodeEvents\"; node_tree(&x); node_tree(&y); }
fn vaults() {}
#[cfg(test)]
mod tests { pub fn take_test() { NodeRunner::new(); } }
";
        let c = counts(FILE, text);
        let keys: Vec<(&str, usize)> = c.iter().map(|((_, w), n)| (w.as_str(), *n)).collect();
        assert_eq!(keys, [("node_tree(", 1), ("pub fn take_folders_wanted", 1)]);
    }

    #[test]
    fn the_list_only_shrinks() {
        let allow = parse_allow_list(
            "allow = [\n  [\"G1\", \"crates/helios-gui/src/library.rs\", \"node_tree(\", 2],\n  [\"G2\", \"crates/helios-gui/src/library.rs\", \"pub fn take_gone\", 1],\n]\n",
        )
        .unwrap();
        assert_eq!(allow[0].gap, "G1");
        assert_eq!(allow[0].lines, 2);
        let mut c = BTreeMap::new();
        c.insert((FILE.to_string(), "node_tree(".to_string()), 2);
        c.insert((FILE.to_string(), "NodeRunner".to_string()), 1);
        let problems = judge(&c, &allow);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[0].contains("`NodeRunner` (a node command runner)"));
        assert!(problems[1].contains("no longer holds `pub fn take_gone`"));
        // One line more, then one fewer, than listed.
        c.remove(&(FILE.to_string(), "NodeRunner".to_string()));
        c.insert((FILE.to_string(), "pub fn take_gone".to_string()), 1);
        c.insert((FILE.to_string(), "node_tree(".to_string()), 3);
        assert!(judge(&c, &allow)[0].contains("allows 2"));
        c.insert((FILE.to_string(), "node_tree(".to_string()), 1);
        assert!(judge(&c, &allow)[0].contains("lower its count"));
        c.insert((FILE.to_string(), "node_tree(".to_string()), 2);
        assert!(judge(&c, &allow).is_empty());
    }

    #[test]
    fn a_bad_line_is_refused() {
        assert!(parse_allow_list("[\"G9\", \"a.rs\", \"x\", 1],").is_err());
        assert!(parse_allow_list("[\"G1\", \"a.rs\", \"x\", 0],").is_err());
        assert!(parse_allow_list("[\"G1\", \"a.rs\", \"x\"],").is_err());
        assert!(
            parse_allow_list("[\"G1\", \"a.rs\", \"x\", 1],\n[\"G2\", \"a.rs\", \"x\", 1],")
                .is_err()
        );
    }

    #[test]
    fn the_panel_files_are_the_listed_files_and_folders() {
        assert!(is_panel("library.rs"));
        assert!(is_panel("library/sources.rs"));
        assert!(!is_panel("library_changed.rs"));
        assert!(!is_panel("persist.rs"));
    }

    /// The list in the repository parses, and names panel files only.
    #[test]
    fn the_repository_list_parses() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let text = std::fs::read_to_string(root.join(ALLOW_LIST)).unwrap();
        let list = parse_allow_list(&text).unwrap();
        assert!(!list.is_empty());
        for a in &list {
            let inner = a
                .path
                .strip_prefix(GUI_SRC)
                .unwrap()
                .trim_start_matches('/');
            assert!(is_panel(inner), "{} is not a panel file", a.path);
        }
    }
}
