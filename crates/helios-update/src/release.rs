//! A GitHub release as the REST API returns it (`GET
//! /repos/{owner}/{repo}/releases/latest` and `…/releases`): its tag, notes
//! and assets, each asset with the SHA-256 GitHub computed (`digest`), and
//! the release's `SHA256SUMS` file as the fallback for the checksums.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::check::required_assets;
use crate::package::Package;

/// The marker opening the notes' "Still coming" list, which the release
/// workflow writes and each bundle's attach job shortens
/// (packaging/release/attach.sh).
pub const COMING_OPEN: &str = "<!-- coming -->";

/// The marker closing the "Still coming" list.
pub const COMING_CLOSE: &str = "<!-- /coming -->";

/// The name of the release's checksums file, every bundle's lines.
pub const SUMS_NAME: &str = "SHA256SUMS";

/// A release. Fields the check does not use are ignored.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Release {
    pub tag_name: String,
    #[serde(default)]
    pub name: Option<String>,
    /// The notes: the version's CHANGELOG section, then the "Still coming"
    /// list while bundles are being attached.
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    /// The release's page.
    #[serde(default)]
    pub html_url: String,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

/// A file attached to a release.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
    /// `sha256:<hex>`, computed by GitHub on upload.
    #[serde(default)]
    pub digest: Option<String>,
}

impl Asset {
    /// The SHA-256 of `digest`, lowercase hex, when it is one.
    pub fn sha256(&self) -> Option<String> {
        let hex = self.digest.as_deref()?.strip_prefix("sha256:")?;
        is_sha256(hex).then(|| hex.to_ascii_lowercase())
    }
}

impl Release {
    /// One release (`releases/latest`).
    pub fn parse(json: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }

    /// A list of releases (`releases`).
    pub fn parse_list(json: &str) -> Result<Vec<Self>, serde_json::Error> {
        serde_json::from_str(json)
    }

    /// The version of the tag, `vX.Y.Z` or `X.Y.Z`.
    pub fn version(&self) -> Option<semver::Version> {
        let tag = self.tag_name.trim();
        semver::Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()
    }

    /// The release of `version` as it is published, written without
    /// asking GitHub: its page, and the files `package` updates from on
    /// `arch` with the `SHA256SUMS` beside them, at the addresses the
    /// release workflow attaches them to. No checksum is known: the
    /// instruction then checks against `SHA256SUMS`. For a version already
    /// out (the one this computer runs, to bring another node level).
    pub fn expected(version: &semver::Version, package: &Package, arch: &str) -> Release {
        let tag = format!("v{version}");
        let base = format!(
            "https://github.com/{}/releases/download/{tag}",
            crate::REPOSITORY
        );
        let assets = required_assets(package, version, arch)
            .into_iter()
            .chain(std::iter::once(SUMS_NAME.to_owned()))
            .map(|name| Asset {
                browser_download_url: format!("{base}/{name}"),
                name,
                size: 0,
                digest: None,
            })
            .collect();
        Release {
            html_url: format!(
                "https://github.com/{}/releases/tag/{tag}",
                crate::REPOSITORY
            ),
            tag_name: tag,
            name: None,
            body: None,
            draft: false,
            prerelease: false,
            published_at: None,
            assets,
        }
    }

    /// The asset named `name`.
    pub fn asset(&self, name: &str) -> Option<&Asset> {
        self.assets.iter().find(|a| a.name == name)
    }

    /// The SHA-256 of the asset named `name`: GitHub's digest, else its
    /// line in `sums` (the release's `SHA256SUMS`). When both are known and
    /// disagree there is no answer: the file is not to be trusted.
    pub fn sha256_of(&self, name: &str, sums: Option<&Sums>) -> Option<String> {
        let digest = self.asset(name).and_then(Asset::sha256);
        let listed = sums.and_then(|s| s.get(name)).map(str::to_owned);
        match (digest, listed) {
            (Some(d), Some(l)) if d != l => None,
            (Some(d), _) => Some(d),
            (None, l) => l,
        }
    }

    /// The download address of `SHA256SUMS`, when attached.
    pub fn sums_url(&self) -> Option<&str> {
        self.asset(SUMS_NAME)
            .map(|a| a.browser_download_url.as_str())
    }

    /// Bundles are still being attached: the notes keep their "Still
    /// coming" list.
    pub fn still_coming(&self) -> bool {
        self.body
            .as_deref()
            .is_some_and(|b| b.contains(COMING_OPEN))
    }

    /// The notes without their "Still coming" list.
    pub fn notes(&self) -> String {
        strip_coming(self.body.as_deref().unwrap_or_default())
    }
}

/// `body` without the "Still coming" list (its markers' lines and every
/// line between), trailing blank lines trimmed. An unclosed list runs to
/// the end.
pub fn strip_coming(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut skip = false;
    for line in body.lines() {
        match line.trim_end() {
            COMING_OPEN => skip = true,
            COMING_CLOSE => skip = false,
            _ if !skip => {
                out.push_str(line);
                out.push('\n');
            }
            _ => {}
        }
    }
    let kept = out.trim_end().len();
    out.truncate(kept);
    out
}

/// A `SHA256SUMS` file: `<hex>  <name>` per line (`sha256sum`'s output,
/// `*` before the name in binary mode).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sums(BTreeMap<String, String>);

impl Sums {
    /// The lines that are a SHA-256 and a name; others are skipped.
    pub fn parse(text: &str) -> Self {
        let map = text
            .lines()
            .filter_map(|line| {
                let (hex, name) = line.trim().split_once(char::is_whitespace)?;
                let name = name.trim_start();
                let name = name.strip_prefix('*').unwrap_or(name);
                (is_sha256(hex) && !name.is_empty())
                    .then(|| (name.to_owned(), hex.to_ascii_lowercase()))
            })
            .collect();
        Self(map)
    }

    /// The SHA-256 listed for `name`.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

fn is_sha256(hex: &str) -> bool {
    hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn latest() -> Release {
        Release::parse(include_str!("../fixtures/latest.json")).unwrap()
    }

    fn sums() -> Sums {
        Sums::parse(include_str!("../fixtures/SHA256SUMS"))
    }

    #[test]
    fn the_latest_release_is_read() {
        let r = latest();
        assert_eq!(r.tag_name, "v0.99.2");
        assert_eq!(r.version(), Some(semver::Version::new(0, 99, 2)));
        assert!(!r.draft && !r.prerelease);
        assert_eq!(
            r.html_url,
            "https://github.com/quazardous/helios/releases/tag/v0.99.2"
        );
        assert_eq!(r.assets.len(), 12);
        let a = r.asset("Helios-0.99.2-x86_64.AppImage").unwrap();
        assert_eq!(
            a.browser_download_url,
            "https://github.com/quazardous/helios/releases/download/v0.99.2/Helios-0.99.2-x86_64.AppImage"
        );
        assert_eq!(a.size, 145_221_632);
        assert!(!r.still_coming());
    }

    #[test]
    fn a_digest_is_a_sha256() {
        let r = latest();
        let a = r.asset("helios-0.99.2-1.x86_64.rpm").unwrap();
        assert_eq!(
            a.sha256().as_deref(),
            Some("3f0a8c4e6b2d1f9e7a5c3b1d9f7e5a3c1b9d7f5e3a1c9b7d5f3e1a9c7b5d3f1e")
        );
        let odd = Asset {
            digest: Some("md5:0123".into()),
            ..a.clone()
        };
        assert_eq!(odd.sha256(), None);
        let short = Asset {
            digest: Some("sha256:abc".into()),
            ..a.clone()
        };
        assert_eq!(short.sha256(), None);
    }

    #[test]
    fn sums_are_read_in_text_and_binary_mode() {
        let s = sums();
        assert_eq!(s.len(), 4);
        assert_eq!(
            s.get("helios_0.99.2_amd64.deb"),
            Some("aa11bb22cc33dd44ee55ff66aa77bb88cc99dd00ee11ff22aa33bb44cc55dd66")
        );
        // `*name`: binary mode.
        assert!(s.get("Helios-0.99.2-x86_64.AppImage").is_some());
        assert!(s.get("not-there").is_none());
        assert!(Sums::parse("garbage\n\nxyz  name\n").is_empty());
    }

    #[test]
    fn the_sha256_comes_from_the_digest_then_the_sums() {
        let r = latest();
        let s = sums();
        // Digest only.
        assert!(r.sha256_of("helios-0.99.2-1.x86_64.rpm", None).is_some());
        // No digest on this asset: SHA256SUMS answers.
        assert_eq!(
            r.sha256_of("helios_0.99.2_amd64.deb", Some(&s)).as_deref(),
            Some("aa11bb22cc33dd44ee55ff66aa77bb88cc99dd00ee11ff22aa33bb44cc55dd66")
        );
        assert_eq!(r.sha256_of("helios_0.99.2_amd64.deb", None), None);
        // Both known and agreeing.
        assert!(
            r.sha256_of("Helios-0.99.2-x86_64.AppImage", Some(&s))
                .is_some()
        );
    }

    #[test]
    fn a_digest_and_sums_that_disagree_give_no_sha256() {
        let r = latest();
        let s = Sums::parse(
            "0000000000000000000000000000000000000000000000000000000000000000  helios-0.99.2-1.x86_64.rpm\n",
        );
        assert_eq!(r.sha256_of("helios-0.99.2-1.x86_64.rpm", Some(&s)), None);
    }

    #[test]
    fn the_sums_url() {
        assert_eq!(
            latest().sums_url(),
            Some("https://github.com/quazardous/helios/releases/download/v0.99.2/SHA256SUMS")
        );
    }

    #[test]
    fn a_list_is_read() {
        let list = Release::parse_list(include_str!("../fixtures/releases.json")).unwrap();
        let tags: Vec<&str> = list.iter().map(|r| r.tag_name.as_str()).collect();
        assert_eq!(
            tags,
            [
                "v0.100.0",
                "v0.100.0-rc.1",
                "v0.99.3",
                "v0.99.2",
                "v0.99.1",
                "v0.99.0",
                "nightly"
            ]
        );
        assert!(list[0].draft);
        assert!(list[1].prerelease);
        assert!(list[2].still_coming());
        assert_eq!(list[6].version(), None);
    }

    #[test]
    fn the_still_coming_list_is_stripped() {
        let body = "## [0.99.3] - 2026-12-05\n\n- A change.\n\n<!-- coming -->\n**Still coming** (each is attached when its job passes):\n- Flatpak bundle <!-- bundle:flatpak -->\n<!-- /coming -->\n";
        assert_eq!(
            strip_coming(body),
            "## [0.99.3] - 2026-12-05\n\n- A change."
        );
        // Unclosed: to the end.
        assert_eq!(strip_coming("a\n<!-- coming -->\nb\n"), "a");
        // Nothing to strip.
        assert_eq!(strip_coming("a\r\nb\r\n"), "a\nb");
        assert_eq!(strip_coming(""), "");
    }

    #[test]
    fn a_bad_document_is_an_error() {
        assert!(Release::parse("{\"message\":\"API rate limit exceeded\"}").is_err());
        assert!(Release::parse_list("not json").is_err());
    }
}
