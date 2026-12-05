//! The tests a crate's sources declare, read without building: each
//! `#[test]` function's path as cargo and nextest name it
//! (`settings::tests::every_setting_is_declared_once_by_one_set`).
//!
//! A `test-crate` job's `filter=` is a substring match on those paths. A
//! filter that matches none makes cargo run nothing: nextest exits 4 ("no
//! tests to run"), and a guard so filtered checks nothing. `manifest
//! check` refuses such a filter before a gate pays for it
//! ([`crate::manifest::filter_problems`]).
//!
//! The reading is approximate: module paths come from the file layout
//! (`src/a/b.rs`, `src/a/b/mod.rs`) and the inline `mod name { … }`
//! blocks, strings and comments set aside. A file that declares a test
//! inside a macro (`fn $name`) makes its target's names unknown: nothing
//! is refused there.

use std::path::{Path, PathBuf};

/// The tests one source file declares.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Declared {
    /// Each test's path inside the file's module (`tests::x`).
    pub names: Vec<String>,
    /// A test function named by a macro: the names are not all known.
    pub generated: bool,
}

/// `source` with its comments, strings and character literals turned to
/// spaces (line breaks kept), so braces and words in them do not count.
fn code_only(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::with_capacity(source.len());
    let blank = |c: char| if c == '\n' { '\n' } else { ' ' };
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        // line comment
        if c == '/' && next == Some('/') {
            while i < chars.len() && chars[i] != '\n' {
                out.push(' ');
                i += 1;
            }
            continue;
        }
        // block comment, nested
        if c == '/' && next == Some('*') {
            let mut depth = 0;
            while i < chars.len() {
                if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                    depth += 1;
                    out.push_str("  ");
                    i += 2;
                } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    out.push_str("  ");
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    out.push(blank(chars[i]));
                    i += 1;
                }
            }
            continue;
        }
        // raw string: r"…", r#"…"#, br#"…"#
        let word_start = i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '_');
        if word_start && (c == 'r' || (c == 'b' && next == Some('r'))) {
            let mut j = if c == 'b' { i + 2 } else { i + 1 };
            let mut hashes = 0;
            while chars.get(j) == Some(&'#') {
                hashes += 1;
                j += 1;
            }
            if chars.get(j) == Some(&'"') {
                out.extend(chars[i..=j].iter().map(|&k| blank(k)));
                j += 1;
                while let Some(&d) = chars.get(j) {
                    if d == '"' && (1..=hashes).all(|h| chars.get(j + h) == Some(&'#')) {
                        for _ in 0..=hashes {
                            out.push(' ');
                        }
                        j += hashes + 1;
                        break;
                    }
                    out.push(blank(d));
                    j += 1;
                }
                i = j;
                continue;
            }
        }
        // string
        if c == '"' {
            out.push(' ');
            i += 1;
            while i < chars.len() {
                let d = chars[i];
                if d == '\\' {
                    out.push(' ');
                    if let Some(&e) = chars.get(i + 1) {
                        out.push(blank(e));
                    }
                    i += 2;
                    continue;
                }
                i += 1;
                if d == '"' {
                    out.push(' ');
                    break;
                }
                out.push(blank(d));
            }
            continue;
        }
        // character literal ('{', '\''), not a lifetime ('a)
        if c == '\'' {
            let len = if next == Some('\\') {
                (i + 2..chars.len().min(i + 12)).find(|&k| chars[k] == '\'')
            } else if chars.get(i + 2) == Some(&'\'') {
                Some(i + 2)
            } else {
                None
            };
            if let Some(end) = len {
                for _ in i..=end {
                    out.push(' ');
                }
                i = end + 1;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Whether an attribute's text (between `#[` and `]`) marks a test:
/// `test`, `tokio::test`, `test(…)`; not `cfg(test)`.
fn is_test_attr(attr: &str) -> bool {
    let path = attr.split('(').next().unwrap_or("").trim();
    path.rsplit("::").next() == Some("test")
}

/// The tests `source` (one Rust file) declares, their paths inside its
/// module.
pub fn declared(source: &str) -> Declared {
    let code: Vec<char> = code_only(source).chars().collect();
    let mut out = Declared::default();
    let mut depth = 0usize;
    // the inline modules open, with the depth inside them
    let mut stack: Vec<(String, usize)> = Vec::new();
    let mut pending_mod: Option<String> = None;
    let mut test_attr = false;
    let ident = |at: usize| -> (String, usize) {
        let mut j = at;
        while j < code.len() && code[j].is_whitespace() {
            j += 1;
        }
        let start = j;
        while j < code.len() && (code[j].is_alphanumeric() || code[j] == '_') {
            j += 1;
        }
        (code[start..j].iter().collect(), j)
    };
    let mut i = 0;
    while i < code.len() {
        let c = code[i];
        if c == '#' {
            let mut j = i + 1;
            if code.get(j) == Some(&'!') {
                j += 1;
            }
            if code.get(j) == Some(&'[') {
                let mut level = 0;
                let start = j + 1;
                while j < code.len() {
                    match code[j] {
                        '[' => level += 1,
                        ']' => {
                            level -= 1;
                            if level == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    j += 1;
                }
                let attr: String = code[start..j.min(code.len())].iter().collect();
                if is_test_attr(&attr) {
                    test_attr = true;
                }
                i = j + 1;
                continue;
            }
        }
        if c.is_alphabetic() || c == '_' {
            let (word, end) = ident(i);
            i = end;
            match word.as_str() {
                "fn" if test_attr => {
                    test_attr = false;
                    let (name, end) = ident(i);
                    if name.is_empty() {
                        out.generated = true;
                    } else {
                        let mut path: Vec<&str> = stack.iter().map(|(m, _)| m.as_str()).collect();
                        path.push(&name);
                        out.names.push(path.join("::"));
                        i = end;
                    }
                }
                "mod" => {
                    let (name, end) = ident(i);
                    if !name.is_empty() {
                        pending_mod = Some(name);
                        i = end;
                    }
                }
                _ => {}
            }
            continue;
        }
        match c {
            '{' => {
                depth += 1;
                if let Some(m) = pending_mod.take() {
                    stack.push((m, depth));
                }
            }
            '}' => {
                while stack.last().is_some_and(|(_, d)| *d == depth) {
                    stack.pop();
                }
                depth = depth.saturating_sub(1);
            }
            ';' => pending_mod = None,
            _ => {}
        }
        i += 1;
    }
    out
}

/// Every `.rs` file under `dir`, sorted.
fn rust_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(rust_files(&p));
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
    out.sort();
    out
}

/// The module path of `file` under the target root folder `root`:
/// `a/b.rs` and `a/b/mod.rs` are `a::b`; `lib.rs` and `main.rs` the root.
fn module_of(root: &Path, file: &Path) -> Vec<String> {
    let Ok(rel) = file.strip_prefix(root) else {
        return Vec::new();
    };
    let mut parts: Vec<String> = rel
        .iter()
        .map(|p| p.to_string_lossy().trim_end_matches(".rs").to_string())
        .collect();
    if parts.len() == 1 && ["lib", "main"].contains(&parts[0].as_str()) {
        parts.clear();
    } else if parts.last().is_some_and(|p| p == "mod") {
        parts.pop();
    }
    parts
}

/// The tests of the files of one target (its root folder `root`, its
/// files `files`).
fn target_tests(root: &Path, files: &[PathBuf], into: &mut Declared) {
    for f in files {
        let Ok(source) = std::fs::read_to_string(f) else {
            continue;
        };
        let d = declared(&source);
        into.generated |= d.generated;
        let module = module_of(root, f);
        for n in d.names {
            let mut path = module.clone();
            path.push(n);
            into.names.push(path.join("::"));
        }
    }
}

/// The tests of the crate in `dir` that a `test-crate` run of the target
/// `target` selects (`lib`, an integration test target, a module of
/// helios-gui's `it` binary; `None`: every target).
pub fn crate_tests(dir: &Path, target: Option<&str>) -> Declared {
    let mut out = Declared::default();
    let src = dir.join("src");
    let tests = dir.join("tests");
    let lib = |out: &mut Declared| target_tests(&src, &rust_files(&src), out);
    // an integration target `t`: tests/t.rs alone, or tests/t/ whole
    let integration = |t: &str, out: &mut Declared| {
        let folder = tests.join(t);
        if folder.join("main.rs").is_file() {
            target_tests(&folder, &rust_files(&folder), out);
            true
        } else if tests.join(format!("{t}.rs")).is_file() {
            let file = tests.join(format!("{t}.rs"));
            let mut d = Declared::default();
            target_tests(&tests, std::slice::from_ref(&file), &mut d);
            // the file's own module path is its target's root
            let prefix = format!("{t}::");
            out.generated |= d.generated;
            out.names.extend(
                d.names
                    .into_iter()
                    .map(|n| n.strip_prefix(&prefix).map(str::to_string).unwrap_or(n)),
            );
            true
        } else {
            false
        }
    };
    match target {
        None => {
            lib(&mut out);
            let Ok(entries) = std::fs::read_dir(&tests) else {
                return out;
            };
            let mut names: Vec<String> = entries
                .flatten()
                .filter_map(|e| {
                    let p = e.path();
                    if p.is_dir() {
                        p.join("main.rs")
                            .is_file()
                            .then(|| e.file_name().to_string_lossy().into_owned())
                    } else {
                        p.extension().is_some_and(|x| x == "rs").then(|| {
                            e.file_name()
                                .to_string_lossy()
                                .trim_end_matches(".rs")
                                .to_string()
                        })
                    }
                })
                .collect();
            names.sort();
            for t in names {
                integration(&t, &mut out);
            }
        }
        Some("lib") => lib(&mut out),
        Some(t) => {
            if !integration(t, &mut out) {
                // a module of helios-gui's `it` binary
                let mut all = Declared::default();
                integration("it", &mut all);
                let prefix = format!("{t}::");
                out.generated |= all.generated;
                out.names
                    .extend(all.names.into_iter().filter(|n| n.starts_with(&prefix)));
            }
        }
    }
    out
}

/// The filters of a `filter=` value as the box runs them: split on `+`,
/// `@` read as `::`.
pub fn filters(value: &str) -> Vec<String> {
    value
        .split('+')
        .filter(|f| !f.is_empty())
        .map(|f| f.replace('@', "::"))
        .collect()
}

/// The filters of `filter` that match none of the tests the `test=`
/// value `test` (or every target, `None`) selects in the crate in `dir`;
/// empty when the names are not all known (a test a macro names).
pub fn dead_filters(dir: &Path, test: Option<&str>, filter: &str) -> Vec<String> {
    let mut known = Declared::default();
    match test {
        None => known = crate_tests(dir, None),
        Some(t) => {
            for target in t.split('+') {
                let d = crate_tests(dir, Some(target));
                known.generated |= d.generated;
                known.names.extend(d.names);
            }
        }
    }
    if known.generated {
        return Vec::new();
    }
    filters(filter)
        .into_iter()
        .filter(|f| !known.names.iter().any(|n| n.contains(f.as_str())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tests_are_named_with_their_inline_modules() {
        let src = r##"
//! A doc with a brace {
mod helpers {
    pub fn x() { let s = "}}}"; let c = '}'; }
}

#[cfg(test)]
mod tests {
    use super::*;

    /* a } in a comment */
    #[test]
    fn first() {}

    mod deeper {
        #[test]
        #[should_panic]
        fn second() { let r = r#"{ "}" "#; }
    }

    #[test]
    fn third<'a>() {}

    fn not_a_test() {}
}

#[tokio::test(flavor = "current_thread")]
async fn at_the_root() {}
"##;
        let d = declared(src);
        assert_eq!(
            d.names,
            [
                "tests::first",
                "tests::deeper::second",
                "tests::third",
                "at_the_root"
            ]
        );
        assert!(!d.generated);
    }

    #[test]
    fn a_test_a_macro_names_makes_the_names_unknown() {
        let d = declared("macro_rules! t { ($n:ident) => { #[test] fn $n() {} } }");
        assert!(d.generated);
    }

    #[test]
    fn a_module_path_comes_from_the_file_layout() {
        let root = Path::new("/c/src");
        assert!(module_of(root, Path::new("/c/src/lib.rs")).is_empty());
        assert_eq!(module_of(root, Path::new("/c/src/a/b.rs")), ["a", "b"]);
        assert_eq!(module_of(root, Path::new("/c/src/a/mod.rs")), ["a"]);
    }

    /// A crate laid out in a temporary folder: `files` as (path, text).
    fn fake_crate(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("xtask-test-scan-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (path, text) in files {
            let p = dir.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        dir
    }

    #[test]
    fn a_filter_that_matches_no_test_is_dead() {
        let dir = fake_crate(
            "dead",
            &[
                ("src/lib.rs", "pub mod settings;\npub mod handback;\n"),
                ("src/settings.rs", "pub const X: u8 = 1;\n"),
                (
                    "src/handback.rs",
                    "#[cfg(test)]\nmod tests {\n    #[test]\n    fn every_worker_is_listed() {}\n}\n",
                ),
                ("tests/shell.rs", "#[test]\nfn commands_run_by_id() {}\n"),
            ],
        );
        // the module exists but holds no test: the filter selects nothing
        assert_eq!(dead_filters(&dir, None, "settings"), ["settings"]);
        assert_eq!(dead_filters(&dir, Some("lib"), "settings"), ["settings"]);
        assert!(dead_filters(&dir, Some("lib"), "handback").is_empty());
        assert!(dead_filters(&dir, Some("lib"), "handback@tests").is_empty());
        // `+` joins filters: only the one matching nothing is named
        assert_eq!(
            dead_filters(&dir, Some("lib"), "handback+settings"),
            ["settings"]
        );
        // an integration target's tests sit at its root
        assert!(dead_filters(&dir, Some("shell"), "commands_run").is_empty());
        assert_eq!(dead_filters(&dir, Some("shell"), "handback"), ["handback"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_module_of_an_it_binary_selects_its_own_tests() {
        let dir = fake_crate(
            "it",
            &[
                ("src/lib.rs", ""),
                ("tests/it/main.rs", "mod bus_names;\nmod dialogs;\n"),
                ("tests/it/bus_names.rs", "#[test]\nfn each_once() {}\n"),
                ("tests/it/dialogs.rs", "#[test]\nfn opens() {}\n"),
            ],
        );
        assert!(dead_filters(&dir, Some("it"), "bus_names::").is_empty());
        assert!(dead_filters(&dir, Some("dialogs"), "opens").is_empty());
        assert_eq!(
            dead_filters(&dir, Some("dialogs"), "each_once"),
            ["each_once"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
