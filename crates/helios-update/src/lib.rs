//! Is a newer Helios out, and how is this copy updated? The pure core of
//! the update check: no network, no user interface, nothing run.
//!
//! - [`package`]: which package this program runs from (`AppImage`, Flatpak,
//!   .deb or .rpm, tarball, the node's container image, a dev build),
//!   decided by a pure function over a snapshot of the environment;
//! - [`release`]: a GitHub release as the REST API returns it
//!   (`releases/latest`, `releases`), its assets and their SHA-256, and
//!   the `SHA256SUMS` file as a fallback for the checksums;
//! - [`check`](mod@check): the running version against a release (`SemVer` precedence),
//!   and whether this package's files are attached yet;
//! - [`instruction`](mod@instruction): how to update, per package, as data (command lines,
//!   a link, or the in-app download marker); Helios never runs them;
//! - [`whats_new`]: the release notes between the running version and the
//!   latest, without their "Still coming" list.
//!
//! Fetching the JSON is the caller's job: one unauthenticated GET, with no
//! version, system or identifier in the request.

pub mod check;
pub mod instruction;
pub mod package;
pub mod release;

pub use check::{ReleaseIs, Verdict, check, compare, parse_version, required_assets};
pub use instruction::{Instruction, Then, instruction};
pub use package::{Format, Package, Program, Snapshot, SystemPackage, detect, marker_path};
pub use release::{Asset, Release, Sums, strip_coming};

/// The GitHub repository releases are published on.
pub const REPOSITORY: &str = "quazardous/helios";

/// The REST endpoint of the latest stable release (drafts, pre-releases
/// and older hotfixes excluded by GitHub and by the release workflow).
pub const LATEST_URL: &str = "https://api.github.com/repos/quazardous/helios/releases/latest";

/// The REST endpoint of the recent releases, for "what's new".
pub const RELEASES_URL: &str =
    "https://api.github.com/repos/quazardous/helios/releases?per_page=30";

/// The release notes of every version above `running` up to `latest`
/// included, newest first, each without its "Still coming" list. Drafts,
/// pre-releases and tags that are not versions are left out.
pub fn whats_new(
    releases: &[Release],
    running: &semver::Version,
    latest: &semver::Version,
) -> Vec<(semver::Version, String)> {
    let mut notes: Vec<(semver::Version, String)> = releases
        .iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(|r| r.version().map(|v| (v, r.notes())))
        .filter(|(v, _)| v.cmp_precedence(running).is_gt() && v.cmp_precedence(latest).is_le())
        .collect();
    notes.sort_by(|a, b| b.0.cmp_precedence(&a.0));
    notes.dedup_by(|a, b| a.0.cmp_precedence(&b.0).is_eq());
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> semver::Version {
        semver::Version::parse(s).unwrap()
    }

    fn releases() -> Vec<Release> {
        Release::parse_list(include_str!("../fixtures/releases.json")).unwrap()
    }

    #[test]
    fn whats_new_keeps_the_versions_above_running_newest_first() {
        let notes = whats_new(&releases(), &v("0.99.0"), &v("0.99.3"));
        let versions: Vec<String> = notes.iter().map(|(v, _)| v.to_string()).collect();
        assert_eq!(versions, ["0.99.3", "0.99.2", "0.99.1"]);
        assert!(notes[0].1.contains("Import window"));
        assert!(notes[2].1.contains("hotfix"));
    }

    #[test]
    fn whats_new_strips_the_still_coming_list() {
        let notes = whats_new(&releases(), &v("0.99.2"), &v("0.99.3"));
        assert_eq!(notes.len(), 1);
        assert!(!notes[0].1.contains("Still coming"));
        assert!(!notes[0].1.contains("<!--"));
        assert!(notes[0].1.trim_end().ends_with("import window."));
    }

    #[test]
    fn whats_new_leaves_out_drafts_and_pre_releases() {
        // The list holds a 0.100.0 draft and a 0.100.0-rc.1 pre-release.
        let notes = whats_new(&releases(), &v("0.99.0"), &v("0.100.0"));
        assert!(notes.iter().all(|(v, _)| v.pre.is_empty()));
        assert!(
            notes
                .iter()
                .all(|(v, _)| *v != semver::Version::new(0, 100, 0))
        );
    }

    #[test]
    fn whats_new_is_empty_when_up_to_date() {
        assert!(whats_new(&releases(), &v("0.99.3"), &v("0.99.3")).is_empty());
    }

    #[test]
    fn whats_new_for_a_dev_build_starts_at_its_release() {
        // 0.99.2-dev.5 is five commits past 0.99.1: 0.99.2 is news.
        let notes = whats_new(&releases(), &v("0.99.2-dev.5+abc1234"), &v("0.99.3"));
        let versions: Vec<String> = notes.iter().map(|(v, _)| v.to_string()).collect();
        assert_eq!(versions, ["0.99.3", "0.99.2"]);
    }
}
