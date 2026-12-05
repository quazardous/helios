//! How to update, per package, as data: command lines to show and copy,
//! a link, or the marker of the `AppImage`'s in-app download. Helios never
//! runs them: a package-managed copy is updated by its manager, on the
//! user's act (no sudo from the app).

use crate::check::required_assets;
use crate::package::{Format, Package};
use crate::release::Release;
use crate::release::Sums;

/// The node's container image, without its tag.
pub const NODE_IMAGE: &str = "ghcr.io/quazardous/helios-node";

/// How to update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Instruction {
    /// Shell lines to run in order, as the user. `sums_url` is the
    /// release's `SHA256SUMS`, to check by hand what a line installs
    /// without checking it; `then` is a step that is not a command.
    Commands {
        lines: Vec<String>,
        sums_url: Option<String>,
        then: Option<Then>,
    },
    /// Download `url` (the release's page is `page`) and use it in place.
    Link {
        page: String,
        url: String,
        sha256: Option<String>,
    },
    /// The `AppImage` downloads its successor itself, on the user's go
    /// (a later step does it): the file, where from, its SHA-256.
    InAppDownload {
        file: String,
        url: String,
        sha256: Option<String>,
    },
}

/// A step after the commands, said in words by the interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Then {
    /// Recreate the container from the image just pulled.
    RecreateContainer,
}

/// How to update `package` on `arch` to `release`; `sums` is the
/// release's `SHA256SUMS` when fetched. `None` while a file it needs is
/// not attached, or a download it checks has no known SHA-256 and no
/// `SHA256SUMS` to check against.
pub fn instruction(
    package: &Package,
    arch: &str,
    release: &Release,
    sums: Option<&Sums>,
) -> Option<Instruction> {
    let version = release.version()?;
    let names = required_assets(package, &version, arch);
    let mut files = Vec::with_capacity(names.len());
    for name in &names {
        let asset = release.asset(name)?;
        files.push((
            name.as_str(),
            asset.browser_download_url.as_str(),
            release.sha256_of(name, sums),
        ));
    }
    let sums_url = release.sums_url().map(str::to_owned);
    Some(match package {
        Package::System {
            format: Format::Rpm,
            ..
        } => {
            let urls: Vec<&str> = files.iter().map(|f| f.1).collect();
            Instruction::Commands {
                lines: vec![format!("sudo dnf install {}", urls.join(" "))],
                sums_url,
                then: None,
            }
        }
        Package::System {
            format: Format::Deb,
            ..
        } => {
            let locals: Vec<String> = files.iter().map(|f| format!("./{}", f.0)).collect();
            let mut lines = download_and_check(&files, sums_url.as_deref())?;
            lines.push(format!("sudo apt install {}", locals.join(" ")));
            Instruction::Commands {
                lines,
                sums_url,
                then: None,
            }
        }
        Package::Flatpak => {
            let mut lines = download_and_check(&files, sums_url.as_deref())?;
            lines.push(format!(
                "flatpak install --user --reinstall ./{}",
                files[0].0
            ));
            Instruction::Commands {
                lines,
                sums_url,
                then: None,
            }
        }
        Package::AppImage { .. } => {
            let (file, url, sha256) = files.swap_remove(0);
            Instruction::InAppDownload {
                file: file.to_owned(),
                url: url.to_owned(),
                sha256,
            }
        }
        Package::Tarball | Package::StaticTarball => {
            let (_, url, sha256) = files.swap_remove(0);
            Instruction::Link {
                page: release.html_url.clone(),
                url: url.to_owned(),
                sha256,
            }
        }
        Package::Container => Instruction::Commands {
            lines: vec![format!("docker pull {NODE_IMAGE}:{version}")],
            sums_url: None,
            then: Some(Then::RecreateContainer),
        },
        Package::DevBuild => Instruction::Commands {
            lines: vec!["cargo xtask install-dev".to_owned()],
            sums_url: None,
            then: None,
        },
    })
}

/// The lines downloading `files` into a fresh folder and checking them:
/// against their known SHA-256s, else the release's `SHA256SUMS`.
fn download_and_check(
    files: &[(&str, &str, Option<String>)],
    sums_url: Option<&str>,
) -> Option<Vec<String>> {
    let fetch: Vec<String> = files.iter().map(|f| format!("-LO {}", f.1)).collect();
    let check = if files.iter().all(|f| f.2.is_some()) {
        let pairs: Vec<String> = files
            .iter()
            .map(|f| format!("{} {}", f.2.as_deref().unwrap_or_default(), f.0))
            .collect();
        format!("printf '%s  %s\\n' {} | sha256sum -c -", pairs.join(" "))
    } else {
        format!("curl -L {} | sha256sum --ignore-missing -c -", sums_url?)
    };
    Some(vec![
        "cd \"$(mktemp -d)\"".to_owned(),
        format!("curl {}", fetch.join(" ")),
        check,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::package::SystemPackage;

    const BASE: &str = "https://github.com/quazardous/helios/releases/download/v0.99.2";

    fn latest() -> Release {
        Release::parse(include_str!("../fixtures/latest.json")).unwrap()
    }

    fn sums() -> Sums {
        Sums::parse(include_str!("../fixtures/SHA256SUMS"))
    }

    fn commands(i: Instruction) -> (Vec<String>, Option<String>, Option<Then>) {
        match i {
            Instruction::Commands {
                lines,
                sums_url,
                then,
            } => (lines, sums_url, then),
            other => panic!("not commands: {other:?}"),
        }
    }

    #[test]
    fn the_expected_release_gives_the_same_lines_as_the_published_one() {
        // A version already out, written without asking GitHub: the same
        // addresses, checked against SHA256SUMS since no digest is known.
        let version = semver::Version::new(0, 99, 2);
        for p in [
            Package::System {
                format: Format::Rpm,
                package: SystemPackage::Node,
            },
            Package::Container,
        ] {
            let expected = Release::expected(&version, &p, "x86_64");
            assert_eq!(
                instruction(&p, "x86_64", &expected, None),
                instruction(&p, "x86_64", &latest(), None),
            );
        }
        let deb = Package::System {
            format: Format::Deb,
            package: SystemPackage::Node,
        };
        let (lines, sums_url, _) = commands(
            instruction(
                &deb,
                "x86_64",
                &Release::expected(&version, &deb, "x86_64"),
                None,
            )
            .unwrap(),
        );
        assert_eq!(sums_url.as_deref(), Some(&*format!("{BASE}/SHA256SUMS")));
        assert!(
            lines
                .last()
                .unwrap()
                .starts_with("sudo apt install ./helios-node_0.99.2")
        );
    }

    #[test]
    fn rpm_is_one_dnf_line_with_both_packages() {
        for (package, name) in [
            (SystemPackage::Desktop, "helios"),
            (SystemPackage::Node, "helios-node"),
        ] {
            let p = Package::System {
                format: Format::Rpm,
                package,
            };
            let (lines, sums_url, then) =
                commands(instruction(&p, "x86_64", &latest(), None).unwrap());
            assert_eq!(
                lines,
                [format!(
                    "sudo dnf install {BASE}/{name}-0.99.2-1.x86_64.rpm {BASE}/helios-cli-0.99.2-1.x86_64.rpm"
                )]
            );
            assert_eq!(sums_url, Some(format!("{BASE}/SHA256SUMS")));
            assert_eq!(then, None);
        }
    }

    #[test]
    fn deb_downloads_checks_then_installs() {
        let p = Package::System {
            format: Format::Deb,
            package: SystemPackage::Desktop,
        };
        // The desktop .deb has no digest: without SHA256SUMS fetched the
        // check reads the release's SHA256SUMS.
        let (lines, ..) = commands(instruction(&p, "x86_64", &latest(), None).unwrap());
        assert_eq!(
            lines,
            [
                "cd \"$(mktemp -d)\"".to_owned(),
                format!(
                    "curl -LO {BASE}/helios_0.99.2_amd64.deb -LO {BASE}/helios-cli_0.99.2_amd64.deb"
                ),
                format!("curl -L {BASE}/SHA256SUMS | sha256sum --ignore-missing -c -"),
                "sudo apt install ./helios_0.99.2_amd64.deb ./helios-cli_0.99.2_amd64.deb"
                    .to_owned(),
            ]
        );
        // With SHA256SUMS fetched every SHA is known: checked in place.
        let (lines, ..) = commands(instruction(&p, "x86_64", &latest(), Some(&sums())).unwrap());
        assert_eq!(
            lines[2],
            "printf '%s  %s\\n' aa11bb22cc33dd44ee55ff66aa77bb88cc99dd00ee11ff22aa33bb44cc55dd66 helios_0.99.2_amd64.deb 5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f helios-cli_0.99.2_amd64.deb | sha256sum -c -"
        );
    }

    #[test]
    fn a_deb_with_nothing_to_check_against_has_no_instruction() {
        let mut r = latest();
        r.assets.retain(|a| a.name != "SHA256SUMS");
        let p = Package::System {
            format: Format::Deb,
            package: SystemPackage::Desktop,
        };
        assert_eq!(instruction(&p, "x86_64", &r, None), None);
    }

    #[test]
    fn flatpak_reinstalls_the_bundle() {
        let (lines, ..) =
            commands(instruction(&Package::Flatpak, "x86_64", &latest(), None).unwrap());
        assert_eq!(lines.len(), 4);
        assert!(lines[2].starts_with("printf '%s  %s\\n' "));
        assert!(
            lines[2]
                .ends_with(" io.github.quazardous.Helios-0.99.2-x86_64.flatpak | sha256sum -c -")
        );
        assert_eq!(
            lines[3],
            "flatpak install --user --reinstall ./io.github.quazardous.Helios-0.99.2-x86_64.flatpak"
        );
    }

    #[test]
    fn appimage_is_the_in_app_download() {
        let i = instruction(
            &Package::AppImage { path: "/a".into() },
            "x86_64",
            &latest(),
            None,
        )
        .unwrap();
        assert_eq!(
            i,
            Instruction::InAppDownload {
                file: "Helios-0.99.2-x86_64.AppImage".into(),
                url: format!("{BASE}/Helios-0.99.2-x86_64.AppImage"),
                sha256: Some(
                    "9b1c3d5e7f9a1b3c5d7e9f1a3b5c7d9e1f3a5b7c9d1e3f5a7b9c1d3e5f7a9b1c".into()
                ),
            }
        );
    }

    #[test]
    fn tarballs_are_a_link() {
        let i = instruction(&Package::Tarball, "x86_64", &latest(), None).unwrap();
        assert!(matches!(
            i,
            Instruction::Link { ref page, ref url, ref sha256 }
                if page == "https://github.com/quazardous/helios/releases/tag/v0.99.2"
                    && url == &format!("{BASE}/helios-0.99.2-linux-x86_64.tar.gz")
                    && sha256.is_some()
        ));
        let i = instruction(&Package::StaticTarball, "aarch64", &latest(), None).unwrap();
        assert!(matches!(
            i,
            Instruction::Link { ref url, .. }
                if url == &format!("{BASE}/helios-node-0.99.2-linux-aarch64-musl.tar.gz")
        ));
    }

    #[test]
    fn the_container_pulls_its_tag() {
        let (lines, sums_url, then) =
            commands(instruction(&Package::Container, "x86_64", &latest(), None).unwrap());
        assert_eq!(lines, ["docker pull ghcr.io/quazardous/helios-node:0.99.2"]);
        assert_eq!(sums_url, None);
        assert_eq!(then, Some(Then::RecreateContainer));
    }

    #[test]
    fn a_dev_build_is_rebuilt() {
        let (lines, ..) =
            commands(instruction(&Package::DevBuild, "x86_64", &latest(), None).unwrap());
        assert_eq!(lines, ["cargo xtask install-dev"]);
    }

    #[test]
    fn a_missing_file_gives_no_instruction() {
        let mut r = latest();
        r.assets.retain(|a| !a.name.starts_with("helios-cli-"));
        let p = Package::System {
            format: Format::Rpm,
            package: SystemPackage::Desktop,
        };
        assert_eq!(instruction(&p, "x86_64", &r, None), None);
    }
}
