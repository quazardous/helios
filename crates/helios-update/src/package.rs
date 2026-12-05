//! Which package this program runs from. One binary ships in several
//! packages (the tarball, the `AppImage`, the .deb and the .rpm hold the same
//! `helios-gui`), so it is decided at run time, by [`detect`] over a
//! [`Snapshot`] of the environment: pure, so every case is a unit test.

use std::path::{Path, PathBuf};

/// Where the desktop's .deb and .rpm install the tarball's folder.
pub const DESKTOP_ROOT: &str = "/opt/helios";

/// The marker the desktop's .deb or .rpm installs, holding `deb` or `rpm`
/// (packaging/linux/nfpm.yaml).
pub const DESKTOP_MARKER: &str = "/opt/helios/PACKAGE";

/// Where the `helios-node` package installs the node.
pub const NODE_EXE: &str = "/usr/bin/helios-node";

/// The marker the `helios-node` .deb or .rpm installs, holding `deb` or
/// `rpm` (packaging/node/nfpm.yaml).
pub const NODE_MARKER: &str = "/usr/lib/helios-node/PACKAGE";

/// The variable the node's container image sets to `container`
/// (packaging/node/Dockerfile).
pub const PACKAGE_ENV: &str = "HELIOS_PACKAGE";

/// The Flatpak id of the development build (`cargo xtask install-dev`).
pub const FLATPAK_DEVEL_ID: &str = "io.github.quazardous.Helios.Devel";

/// The program asking: the desktop window or the headless node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    Desktop,
    Node,
}

/// A system package's format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Deb,
    Rpm,
}

/// Which system package: each is updated together with `helios-cli`,
/// which it requires at the same version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemPackage {
    /// `helios`, the desktop (its folder `/opt/helios` also holds a node).
    Desktop,
    /// `helios-node`, the headless node for a NAS or a server.
    Node,
}

/// The package this program runs from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Package {
    /// The `AppImage` at this path (`$APPIMAGE`).
    AppImage { path: PathBuf },
    /// The Flatpak bundle (Helios is not on Flathub).
    Flatpak,
    /// A .deb or .rpm.
    System {
        format: Format,
        package: SystemPackage,
    },
    /// The desktop's tarball, run in place.
    Tarball,
    /// The node's static (musl) tarball, run in place.
    StaticTarball,
    /// The node's container image.
    Container,
    /// A development build (`X.Y.Z-dev.N+commit`, or the Devel Flatpak).
    DevBuild,
}

impl Package {
    /// The package's name as a node reports it in its status record
    /// (`package`): `appimage`, `flatpak`, `rpm`, `deb`, `node-rpm`,
    /// `node-deb`, `tarball`, `static-tarball`, `container` or `dev`.
    pub fn key(&self) -> &'static str {
        match self {
            Package::AppImage { .. } => "appimage",
            Package::Flatpak => "flatpak",
            Package::System {
                format: Format::Rpm,
                package: SystemPackage::Desktop,
            } => "rpm",
            Package::System {
                format: Format::Deb,
                package: SystemPackage::Desktop,
            } => "deb",
            Package::System {
                format: Format::Rpm,
                package: SystemPackage::Node,
            } => "node-rpm",
            Package::System {
                format: Format::Deb,
                package: SystemPackage::Node,
            } => "node-deb",
            Package::Tarball => "tarball",
            Package::StaticTarball => "static-tarball",
            Package::Container => "container",
            Package::DevBuild => "dev",
        }
    }

    /// The package [`Package::key`] names; `None` for a name unknown
    /// here (a newer node's). An `AppImage` read back has no path: another
    /// node's file is not this one's to know.
    pub fn from_key(key: &str) -> Option<Package> {
        let system = |format, package| Package::System { format, package };
        Some(match key {
            "appimage" => Package::AppImage {
                path: PathBuf::new(),
            },
            "flatpak" => Package::Flatpak,
            "rpm" => system(Format::Rpm, SystemPackage::Desktop),
            "deb" => system(Format::Deb, SystemPackage::Desktop),
            "node-rpm" => system(Format::Rpm, SystemPackage::Node),
            "node-deb" => system(Format::Deb, SystemPackage::Node),
            "tarball" => Package::Tarball,
            "static-tarball" => Package::StaticTarball,
            "container" => Package::Container,
            "dev" => Package::DevBuild,
            _ => return None,
        })
    }
}

/// What [`detect`] looks at, gathered by [`Snapshot::capture`] or written
/// by hand in tests.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// The running version (`HELIOS_VERSION`).
    pub version: String,
    /// The node asks, else the desktop.
    pub node: bool,
    /// `$APPIMAGE`.
    pub appimage: Option<PathBuf>,
    /// `$FLATPAK_ID`.
    pub flatpak_id: Option<String>,
    /// `$HELIOS_PACKAGE`.
    pub package_env: Option<String>,
    /// The program's own path, links resolved.
    pub exe: Option<PathBuf>,
    /// The contents of the marker at [`marker_path`] of `exe`, if read.
    pub marker: Option<String>,
    /// Built for musl (the node's static tarballs and container image).
    pub static_build: bool,
}

impl Snapshot {
    /// The environment of this process.
    pub fn capture(version: &str, program: Program) -> Self {
        let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
        let exe = std::env::current_exe().ok();
        let marker = exe
            .as_deref()
            .and_then(marker_path)
            .and_then(|path| std::fs::read_to_string(path).ok());
        Self {
            version: version.to_owned(),
            node: program == Program::Node,
            appimage: var("APPIMAGE").map(PathBuf::from),
            flatpak_id: var("FLATPAK_ID").map(|v| v.to_string_lossy().into_owned()),
            package_env: var(PACKAGE_ENV).map(|v| v.to_string_lossy().into_owned()),
            exe,
            marker,
            static_build: cfg!(target_env = "musl"),
        }
    }
}

/// The marker file a system package installs for the program at `exe`:
/// the desktop's under `/opt/helios`, the node's for `/usr/bin/helios-node`.
pub fn marker_path(exe: &Path) -> Option<&'static Path> {
    if exe.starts_with(DESKTOP_ROOT) {
        Some(Path::new(DESKTOP_MARKER))
    } else if exe == Path::new(NODE_EXE) {
        Some(Path::new(NODE_MARKER))
    } else {
        None
    }
}

/// The package `s` describes. In order: a dev build (its version or the
/// Devel Flatpak), the container (`HELIOS_PACKAGE=container`), an
/// `AppImage`, a Flatpak, a .deb or .rpm (the program in the package's place
/// and its marker read), else a tarball run in place. A program in a
/// package's place without a readable marker is a copy, a tarball.
pub fn detect(s: &Snapshot) -> Package {
    if s.version.contains("-dev.") || s.flatpak_id.as_deref() == Some(FLATPAK_DEVEL_ID) {
        return Package::DevBuild;
    }
    if s.package_env.as_deref().map(str::trim) == Some("container") {
        return Package::Container;
    }
    if let Some(path) = &s.appimage {
        return Package::AppImage { path: path.clone() };
    }
    if s.flatpak_id.is_some() {
        return Package::Flatpak;
    }
    if let Some(exe) = &s.exe {
        let format = match s.marker.as_deref().map(str::trim) {
            Some("deb") => Some(Format::Deb),
            Some("rpm") => Some(Format::Rpm),
            _ => None,
        };
        let package = if exe.starts_with(DESKTOP_ROOT) {
            Some(SystemPackage::Desktop)
        } else if exe == Path::new(NODE_EXE) {
            Some(SystemPackage::Node)
        } else {
            None
        };
        if let (Some(format), Some(package)) = (format, package) {
            return Package::System { format, package };
        }
    }
    if s.node && s.static_build {
        Package::StaticTarball
    } else {
        Package::Tarball
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_package_key_reads_back() {
        let all = [
            Package::AppImage {
                path: PathBuf::new(),
            },
            Package::Flatpak,
            Package::System {
                format: Format::Rpm,
                package: SystemPackage::Desktop,
            },
            Package::System {
                format: Format::Deb,
                package: SystemPackage::Desktop,
            },
            Package::System {
                format: Format::Rpm,
                package: SystemPackage::Node,
            },
            Package::System {
                format: Format::Deb,
                package: SystemPackage::Node,
            },
            Package::Tarball,
            Package::StaticTarball,
            Package::Container,
            Package::DevBuild,
        ];
        for p in all {
            assert_eq!(Package::from_key(p.key()), Some(p.clone()), "{}", p.key());
        }
        assert_eq!(Package::from_key("snap"), None);
    }

    fn stable() -> Snapshot {
        Snapshot {
            version: "0.99.2".into(),
            exe: Some("/home/me/helios-0.99.2/bin/helios-gui".into()),
            ..Snapshot::default()
        }
    }

    #[test]
    fn an_appimage_is_known_by_its_variable() {
        let s = Snapshot {
            appimage: Some("/home/me/Apps/Helios-0.99.2-x86_64.AppImage".into()),
            exe: Some("/tmp/.mount_HeliosXYZ/usr/bin/helios-gui".into()),
            ..stable()
        };
        assert_eq!(
            detect(&s),
            Package::AppImage {
                path: "/home/me/Apps/Helios-0.99.2-x86_64.AppImage".into()
            }
        );
    }

    #[test]
    fn a_flatpak_is_known_by_its_id() {
        let s = Snapshot {
            flatpak_id: Some("io.github.quazardous.Helios".into()),
            exe: Some("/app/bin/helios-gui".into()),
            ..stable()
        };
        assert_eq!(detect(&s), Package::Flatpak);
    }

    #[test]
    fn the_devel_flatpak_is_a_dev_build() {
        let s = Snapshot {
            flatpak_id: Some(FLATPAK_DEVEL_ID.into()),
            ..stable()
        };
        assert_eq!(detect(&s), Package::DevBuild);
    }

    #[test]
    fn a_dev_version_is_a_dev_build_whatever_its_package() {
        let s = Snapshot {
            version: "0.99.3-dev.18+be34c639".into(),
            appimage: Some("/home/me/Helios.AppImage".into()),
            ..stable()
        };
        assert_eq!(detect(&s), Package::DevBuild);
    }

    #[test]
    fn the_desktop_rpm_and_deb_are_known_by_their_place_and_marker() {
        for (marker, format) in [("rpm\n", Format::Rpm), ("deb\n", Format::Deb)] {
            let s = Snapshot {
                exe: Some("/opt/helios/bin/helios-gui".into()),
                marker: Some(marker.into()),
                ..stable()
            };
            assert_eq!(
                detect(&s),
                Package::System {
                    format,
                    package: SystemPackage::Desktop
                }
            );
        }
    }

    #[test]
    fn the_node_in_the_desktop_folder_belongs_to_the_desktop_package() {
        let s = Snapshot {
            node: true,
            exe: Some("/opt/helios/bin/helios-node".into()),
            marker: Some("rpm".into()),
            ..stable()
        };
        assert_eq!(
            detect(&s),
            Package::System {
                format: Format::Rpm,
                package: SystemPackage::Desktop
            }
        );
    }

    #[test]
    fn the_node_package_is_known_by_its_place_and_marker() {
        let s = Snapshot {
            node: true,
            exe: Some(NODE_EXE.into()),
            marker: Some("deb".into()),
            ..stable()
        };
        assert_eq!(
            detect(&s),
            Package::System {
                format: Format::Deb,
                package: SystemPackage::Node
            }
        );
    }

    #[test]
    fn the_package_place_without_a_marker_is_a_copy() {
        let s = Snapshot {
            exe: Some("/opt/helios/bin/helios-gui".into()),
            marker: Some("something else".into()),
            ..stable()
        };
        assert_eq!(detect(&s), Package::Tarball);
        let s = Snapshot { marker: None, ..s };
        assert_eq!(detect(&s), Package::Tarball);
    }

    #[test]
    fn the_container_is_known_by_its_variable() {
        let s = Snapshot {
            node: true,
            static_build: true,
            package_env: Some("container".into()),
            exe: Some("/usr/local/bin/helios-node".into()),
            ..stable()
        };
        assert_eq!(detect(&s), Package::Container);
    }

    #[test]
    fn anything_else_is_a_tarball_static_for_a_musl_node() {
        assert_eq!(detect(&stable()), Package::Tarball);
        let s = Snapshot {
            node: true,
            static_build: true,
            exe: Some("/srv/helios/helios-node".into()),
            ..stable()
        };
        assert_eq!(detect(&s), Package::StaticTarball);
        // A glibc node out of the desktop tarball.
        let s = Snapshot {
            static_build: false,
            ..s
        };
        assert_eq!(detect(&s), Package::Tarball);
    }

    #[test]
    fn marker_paths() {
        assert_eq!(
            marker_path(Path::new("/opt/helios/bin/helios-gui")),
            Some(Path::new(DESKTOP_MARKER))
        );
        assert_eq!(
            marker_path(Path::new(NODE_EXE)),
            Some(Path::new(NODE_MARKER))
        );
        assert_eq!(marker_path(Path::new("/opt/heliosx/bin/helios-gui")), None);
        assert_eq!(marker_path(Path::new("/usr/local/bin/helios-node")), None);
    }

    #[test]
    fn capture_reads_this_process() {
        let s = Snapshot::capture("0.99.2", Program::Node);
        assert!(s.node);
        assert_eq!(s.version, "0.99.2");
        assert!(s.exe.is_some());
    }
}
