//! The `helios-gui` program's command line, run as a process: `--help`
//! and `--version` end at once, creating no folder; an unknown option or
//! a bad profile name ends with the usage and exit code 2. Each run gets
//! an empty home and no display, so even a broken check could neither
//! open a window nor reach real data.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn empty_home(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("helios-command-line-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(home: &Path, args: &[&str]) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_helios-gui"));
    c.args(args)
        .env_clear()
        .env("HOME", home)
        .env("XDG_RUNTIME_DIR", home)
        .env("PATH", std::env::var_os("PATH").unwrap_or_default());
    c.output().expect("helios-gui runs")
}

fn is_empty(dir: &Path) -> bool {
    std::fs::read_dir(dir).unwrap().next().is_none()
}

#[test]
fn help_and_version_print_and_exit_without_creating_anything() {
    let home = empty_home("help");
    for args in [
        &["--help"][..],
        &["-h"],
        &["--profile", "test", "--help"],
        &["--version"],
    ] {
        let out = run(&home, args);
        assert_eq!(out.status.code(), Some(0), "{args:?}: {out:?}");
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(
            said.contains("--profile NAME") || said.starts_with("helios-gui "),
            "{args:?}: {said}"
        );
        assert!(
            is_empty(&home),
            "{args:?} created files in {}",
            home.display()
        );
    }
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn an_unknown_option_or_a_bad_profile_is_refused_with_the_usage() {
    let home = empty_home("refused");
    for args in [&["--nope"][..], &["--profile", "../real"], &["--profile"]] {
        let out = run(&home, args);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {out:?}");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(said.contains("Usage: helios-gui"), "{args:?}: {said}");
        assert!(
            is_empty(&home),
            "{args:?} created files in {}",
            home.display()
        );
    }
    let _ = std::fs::remove_dir_all(&home);
}
