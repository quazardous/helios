//! `helios --version` prints the workspace version: the release workflow's
//! first check of a packaged build.

use std::process::Command;

#[test]
fn the_cli_says_its_version() {
    for flag in ["--version", "-V"] {
        let out = Command::new(env!("CARGO_BIN_EXE_helios"))
            .arg(flag)
            .output()
            .unwrap();
        assert!(out.status.success());
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            format!("helios {}", env!("CARGO_PKG_VERSION"))
        );
    }
}

/// `helios-node --version` too: the static node's smoke test and its
/// container image check it before anything else.
#[test]
fn the_node_says_its_version() {
    for flag in ["--version", "-V"] {
        let out = Command::new(env!("CARGO_BIN_EXE_helios-node"))
            .arg(flag)
            .output()
            .unwrap();
        assert!(out.status.success());
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            format!("helios-node {}", env!("CARGO_PKG_VERSION"))
        );
    }
}
