//! The running version against a release, and whether this package's
//! files are attached yet: the release workflow publishes the Release
//! first, then attaches each bundle by its own job, so a newer version is
//! only offered once the files this package updates from are there.

use semver::Version;

use crate::instruction::{Instruction, instruction};
use crate::package::{Format, Package, SystemPackage};
use crate::release::{Release, Sums};

/// The release against the running version, by `SemVer` precedence (build
/// metadata ignored). A dev build `X.Y.Z-dev.N+commit` sits after the
/// release it was built from and before `X.Y.Z`, so a newer stable is
/// still news for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReleaseIs {
    Newer,
    Same,
    Older,
}

/// The running version, `X.Y.Z`, `vX.Y.Z` or `X.Y.Z-dev.N+commit`.
pub fn parse_version(text: &str) -> Option<Version> {
    let text = text.trim();
    Version::parse(text.strip_prefix('v').unwrap_or(text)).ok()
}

/// `release` against `running`.
pub fn compare(running: &Version, release: &Version) -> ReleaseIs {
    match release.cmp_precedence(running) {
        std::cmp::Ordering::Greater => ReleaseIs::Newer,
        std::cmp::Ordering::Equal => ReleaseIs::Same,
        std::cmp::Ordering::Less => ReleaseIs::Older,
    }
}

/// What the check says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The running version is the release's.
    UpToDate,
    /// The running version is above the release (a dev build, or a
    /// release not marked latest yet).
    Ahead,
    /// A newer version exists, but this package's files are not all
    /// attached: say nothing yet. `still_coming` when the release notes
    /// still list bundles being attached.
    Pending {
        version: Version,
        missing: Vec<String>,
        still_coming: bool,
    },
    /// A newer version, and how to update this package to it.
    Available {
        version: Version,
        instruction: Instruction,
    },
}

/// The asset names `package` updates from at `version`, on `arch` (Rust's
/// `std::env::consts::ARCH`: `x86_64`, `aarch64`). A .deb or .rpm comes
/// with `helios-cli`, which it requires at the same version. A dev build
/// has none: it is rebuilt from the sources.
pub fn required_assets(package: &Package, version: &Version, arch: &str) -> Vec<String> {
    let v = version;
    let deb_arch = match arch {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    };
    match package {
        Package::AppImage { .. } => vec![format!("Helios-{v}-{arch}.AppImage")],
        Package::Flatpak => vec![format!("io.github.quazardous.Helios-{v}-{arch}.flatpak")],
        Package::System { format, package } => {
            let name = match package {
                SystemPackage::Desktop => "helios",
                SystemPackage::Node => "helios-node",
            };
            [name, "helios-cli"]
                .iter()
                .map(|n| match format {
                    Format::Deb => format!("{n}_{v}_{deb_arch}.deb"),
                    Format::Rpm => format!("{n}-{v}-1.{arch}.rpm"),
                })
                .collect()
        }
        Package::Tarball => vec![format!("helios-{v}-linux-{arch}.tar.gz")],
        // The image is built from the static tarballs and pushed once
        // they are attached.
        Package::StaticTarball | Package::Container => {
            vec![format!("helios-node-{v}-linux-{arch}-musl.tar.gz")]
        }
        Package::DevBuild => Vec::new(),
    }
}

/// The verdict for `package` on `arch`, running `running`, against
/// `latest` (`releases/latest`); `sums` is the release's `SHA256SUMS`
/// when it was fetched. `None` when the release's tag is not a version.
pub fn check(
    package: &Package,
    arch: &str,
    running: &Version,
    latest: &Release,
    sums: Option<&Sums>,
) -> Option<Verdict> {
    let version = latest.version()?;
    Some(match compare(running, &version) {
        ReleaseIs::Same => Verdict::UpToDate,
        ReleaseIs::Older => Verdict::Ahead,
        ReleaseIs::Newer => {
            let missing: Vec<String> = required_assets(package, &version, arch)
                .into_iter()
                .filter(|name| latest.asset(name).is_none())
                .collect();
            match instruction(package, arch, latest, sums) {
                Some(instruction) if missing.is_empty() => Verdict::Available {
                    version,
                    instruction,
                },
                _ => Verdict::Pending {
                    version,
                    missing,
                    still_coming: latest.still_coming(),
                },
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        parse_version(s).unwrap()
    }

    fn latest() -> Release {
        Release::parse(include_str!("../fixtures/latest.json")).unwrap()
    }

    fn coming() -> Release {
        let list = Release::parse_list(include_str!("../fixtures/releases.json")).unwrap();
        list.into_iter().find(|r| r.tag_name == "v0.99.3").unwrap()
    }

    const RPM: Package = Package::System {
        format: Format::Rpm,
        package: SystemPackage::Desktop,
    };

    #[test]
    fn versions_are_read() {
        assert_eq!(v("0.99.2"), Version::new(0, 99, 2));
        assert_eq!(v("v0.99.2"), Version::new(0, 99, 2));
        assert_eq!(v(" 0.99.3-dev.18+be34c639\n").pre.as_str(), "dev.18");
        assert_eq!(parse_version("0.99"), None);
    }

    #[test]
    fn newer_same_older() {
        assert_eq!(compare(&v("0.99.1"), &v("0.99.2")), ReleaseIs::Newer);
        assert_eq!(compare(&v("0.99.2"), &v("0.99.2")), ReleaseIs::Same);
        assert_eq!(compare(&v("0.100.0"), &v("0.99.2")), ReleaseIs::Older);
        // 0.100 is above 0.99, not below as text.
        assert_eq!(compare(&v("0.99.9"), &v("0.100.0")), ReleaseIs::Newer);
    }

    #[test]
    fn a_dev_build_compares_against_stable() {
        // 18 commits past 0.99.1: below 0.99.2, above 0.99.1.
        let dev = v("0.99.2-dev.18+be34c639");
        assert_eq!(compare(&dev, &v("0.99.2")), ReleaseIs::Newer);
        assert_eq!(compare(&dev, &v("0.99.1")), ReleaseIs::Older);
        // Build metadata does not count.
        assert_eq!(compare(&v("0.99.2+abc"), &v("0.99.2")), ReleaseIs::Same);
    }

    #[test]
    fn required_assets_per_package() {
        let v = v("0.99.2");
        let names = |p: &Package, arch: &str| required_assets(p, &v, arch);
        assert_eq!(
            names(&Package::AppImage { path: "/a".into() }, "x86_64"),
            ["Helios-0.99.2-x86_64.AppImage"]
        );
        assert_eq!(
            names(&Package::Flatpak, "x86_64"),
            ["io.github.quazardous.Helios-0.99.2-x86_64.flatpak"]
        );
        assert_eq!(
            names(&RPM, "x86_64"),
            [
                "helios-0.99.2-1.x86_64.rpm",
                "helios-cli-0.99.2-1.x86_64.rpm"
            ]
        );
        assert_eq!(
            names(
                &Package::System {
                    format: Format::Deb,
                    package: SystemPackage::Node
                },
                "x86_64"
            ),
            [
                "helios-node_0.99.2_amd64.deb",
                "helios-cli_0.99.2_amd64.deb"
            ]
        );
        assert_eq!(
            names(&Package::Tarball, "x86_64"),
            ["helios-0.99.2-linux-x86_64.tar.gz"]
        );
        assert_eq!(
            names(&Package::Container, "aarch64"),
            ["helios-node-0.99.2-linux-aarch64-musl.tar.gz"]
        );
        assert!(names(&Package::DevBuild, "x86_64").is_empty());
    }

    #[test]
    fn up_to_date_and_ahead() {
        let r = latest();
        assert_eq!(
            check(&RPM, "x86_64", &v("0.99.2"), &r, None),
            Some(Verdict::UpToDate)
        );
        assert_eq!(
            check(&RPM, "x86_64", &v("0.99.3-dev.2+abc"), &r, None),
            Some(Verdict::Ahead)
        );
    }

    #[test]
    fn available_when_every_file_is_attached() {
        let r = latest();
        for package in [
            RPM,
            Package::System {
                format: Format::Deb,
                package: SystemPackage::Desktop,
            },
            Package::System {
                format: Format::Rpm,
                package: SystemPackage::Node,
            },
            Package::AppImage { path: "/a".into() },
            Package::Flatpak,
            Package::Tarball,
            Package::StaticTarball,
            Package::Container,
            Package::DevBuild,
        ] {
            let verdict = check(&package, "x86_64", &v("0.99.1"), &r, None).unwrap();
            assert!(
                matches!(verdict, Verdict::Available { ref version, .. } if *version == Version::new(0, 99, 2)),
                "{package:?}: {verdict:?}"
            );
        }
    }

    #[test]
    fn an_rpm_waits_for_its_cli_too() {
        // 0.99.3 has the desktop rpm, not helios-cli's yet.
        let verdict = check(&RPM, "x86_64", &v("0.99.2"), &coming(), None).unwrap();
        assert_eq!(
            verdict,
            Verdict::Pending {
                version: Version::new(0, 99, 3),
                missing: vec!["helios-cli-0.99.3-1.x86_64.rpm".into()],
                still_coming: true,
            }
        );
    }

    #[test]
    fn a_bundle_still_coming_is_pending() {
        let verdict = check(&Package::Flatpak, "x86_64", &v("0.99.2"), &coming(), None).unwrap();
        assert!(
            matches!(verdict, Verdict::Pending { still_coming: true, ref missing, .. } if missing.len() == 1)
        );
        // The AppImage is attached: offered.
        let verdict = check(
            &Package::AppImage { path: "/a".into() },
            "x86_64",
            &v("0.99.2"),
            &coming(),
            None,
        )
        .unwrap();
        assert!(matches!(verdict, Verdict::Available { .. }));
    }

    #[test]
    fn an_arch_never_published_is_pending_with_nothing_coming() {
        let verdict = check(&Package::Tarball, "riscv64", &v("0.99.1"), &latest(), None).unwrap();
        assert!(matches!(
            verdict,
            Verdict::Pending {
                still_coming: false,
                ..
            }
        ));
    }

    #[test]
    fn a_tag_that_is_not_a_version_gives_no_verdict() {
        let mut r = latest();
        r.tag_name = "nightly".into();
        assert_eq!(check(&RPM, "x86_64", &v("0.99.1"), &r, None), None);
    }
}
