//! Data profiles: `--profile NAME` (or `HELIOS_PROFILE=NAME`) gives a
//! launch its own settings, layout, caches, logs and library in one
//! switch (see `docs/profiles.md`).
//!
//! A profile moves Helios's four user folders (config, data, state,
//! cache) under `helios-profiles/NAME/` in each XDG base directory: the
//! profile's configuration is `$XDG_CONFIG_HOME/helios-profiles/NAME/helios`,
//! its library `$XDG_DATA_HOME/helios-profiles/NAME/helios/library.db`.
//! It does so by setting the four `XDG_*_HOME` variables of the process as
//! it starts ([`apply`]), so every crate that reads them (settings, the
//! cache service, AI, plugins, logs, crash reports) follows without
//! knowing profiles, and so does a Helios this one starts (a workspace's
//! window, a restart). The values they had are kept in
//! `HELIOS_PROFILE_BASE_*` beside them, so applying a profile twice, or
//! another one in a child, always derives from the same base.
//!
//! The profile `default` is Helios as it always was: no variable changes.

use std::path::{Path, PathBuf};

/// The flag naming the profile.
pub const FLAG: &str = "--profile";

/// The environment variable naming the profile, when the flag does not.
pub const ENV: &str = "HELIOS_PROFILE";

/// The profile used when none is named: Helios's usual folders.
pub const DEFAULT: &str = "default";

/// The folder, in each XDG base directory, holding the profiles.
pub const PROFILES_DIR: &str = "helios-profiles";

/// The prefix of the variables keeping the XDG values a profile replaced.
pub const BASE_PREFIX: &str = "HELIOS_PROFILE_BASE_";

/// The longest profile name.
pub const MAX_NAME: usize = 40;

/// The XDG variables a profile moves, with their default under `HOME`.
pub const KINDS: [(&str, &str); 4] = [
    ("XDG_CONFIG_HOME", ".config"),
    ("XDG_DATA_HOME", ".local/share"),
    ("XDG_STATE_HOME", ".local/state"),
    ("XDG_CACHE_HOME", ".cache"),
];

/// A launch's profile, its name checked ([`check_name`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    name: String,
}

impl Profile {
    /// The profile named `name`, if it is a valid name.
    pub fn new(name: &str) -> Result<Profile, String> {
        check_name(name)?;
        Ok(Profile { name: name.into() })
    }

    /// The default profile.
    pub fn default_profile() -> Profile {
        Profile {
            name: DEFAULT.into(),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether this is the default profile (Helios's usual folders).
    pub fn is_default(&self) -> bool {
        self.name == DEFAULT
    }
}

/// Checks a profile name: 1 to [`MAX_NAME`] characters, lowercase ASCII
/// letters, digits, `-` and `_`, starting with a letter or a digit. It is
/// a folder's name, so nothing that could leave the profiles folder
/// (`/`, `..`) or differ only by case passes.
pub fn check_name(name: &str) -> Result<(), String> {
    let ok_first = name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    let ok_rest = name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if ok_first && ok_rest && name.len() <= MAX_NAME {
        Ok(())
    } else {
        Err(format!(
            "{FLAG} {name:?}: a profile name is 1 to {MAX_NAME} lowercase letters, digits, '-' or '_', starting with a letter or a digit"
        ))
    }
}

/// The profile a launch names: `--profile NAME` (the last one given),
/// else [`ENV`], else [`DEFAULT`]. An invalid name is an error, never
/// the default: a typo must not open the real data.
pub fn named(args: &[String], env: impl Fn(&str) -> Option<String>) -> Result<Profile, String> {
    let mut from_flag = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--" {
            break;
        }
        if args[i] == FLAG {
            from_flag = Some(
                args.get(i + 1)
                    .ok_or_else(|| format!("{FLAG} takes a NAME"))?
                    .clone(),
            );
            i += 1;
        }
        i += 1;
    }
    match from_flag {
        Some(name) => Profile::new(&name),
        None => match env(ENV).filter(|v| !v.is_empty()) {
            Some(name) => Profile::new(&name).map_err(|e| format!("{ENV}: {e}")),
            None => Ok(Profile::default_profile()),
        },
    }
}

/// The variable keeping the value `var` had before a profile replaced it.
pub fn base_var(var: &str) -> String {
    format!("{BASE_PREFIX}{var}")
}

/// The environment changes that give `profile` its folders, from the
/// environment `env` gives: each variable with its new value, `None` to
/// remove it. Derived from the values kept in `HELIOS_PROFILE_BASE_*`
/// when there are some (a profile already applied), so the plan is the
/// same however many times it runs. The default profile changes nothing,
/// unless a profile was applied before (a child of a profiled Helios
/// started with `--profile default`): the base values come back.
///
/// Profiles move the XDG folders, which Helios uses on Linux and the
/// BSDs only: elsewhere a profile other than the default is refused.
pub fn plan(
    profile: &Profile,
    env: impl Fn(&str) -> Option<String>,
) -> Result<Vec<(String, Option<String>)>, String> {
    let mut changes = Vec::new();
    if profile.is_default() {
        for (var, _) in KINDS {
            let base = base_var(var);
            if let Some(kept) = env(&base) {
                changes.push((var.to_string(), Some(kept).filter(|v| !v.is_empty())));
                changes.push((base, None));
            }
        }
        if env(ENV).is_some() {
            changes.push((ENV.to_string(), None));
        }
        return Ok(changes);
    }
    if cfg!(any(windows, target_os = "macos")) {
        return Err(format!(
            "{FLAG}: profiles are not available on this system yet (Linux and the BSDs only)"
        ));
    }
    for (var, under_home) in KINDS {
        let base = base_var(var);
        let original = match env(&base) {
            Some(kept) => Some(kept).filter(|v| !v.is_empty()),
            None => env(var),
        };
        let root = match original
            .as_deref()
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
        {
            Some(p) => p,
            None => env("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .ok_or_else(|| format!("{FLAG}: neither {var} nor HOME is set"))?
                .join(under_home),
        };
        changes.push((
            var.to_string(),
            Some(root_of(&root, profile).display().to_string()),
        ));
        changes.push((base, Some(original.unwrap_or_default())));
    }
    changes.push((ENV.to_string(), Some(profile.name.clone())));
    Ok(changes)
}

/// The XDG base directory a profile uses in place of `xdg_root`:
/// `xdg_root/helios-profiles/NAME`.
pub fn root_of(xdg_root: &Path, profile: &Profile) -> PathBuf {
    xdg_root.join(PROFILES_DIR).join(&profile.name)
}

/// `env` as `changes` leave it: what the process reads once the plan
/// is applied.
pub fn overlaid<'a>(
    changes: &'a [(String, Option<String>)],
    env: impl Fn(&str) -> Option<String> + 'a,
) -> impl Fn(&str) -> Option<String> + 'a {
    move |name| match changes.iter().rev().find(|(v, _)| v == name) {
        Some((_, value)) => value.clone(),
        None => env(name),
    }
}

/// The profile of this process, set once by [`apply`].
static CURRENT: std::sync::OnceLock<Profile> = std::sync::OnceLock::new();

/// The profile this process runs on ([`apply`]); the default one before
/// (tests, tools).
pub fn current() -> Profile {
    CURRENT
        .get()
        .cloned()
        .unwrap_or_else(Profile::default_profile)
}

/// The name of this process's profile when it is not the default: what
/// the title bar and the status bar show.
pub fn shown_name() -> Option<String> {
    let p = current();
    (!p.is_default()).then_some(p.name)
}

/// Gives this process `profile`'s folders: applies [`plan`] to its
/// environment. Called first thing in `main`, before any thread starts
/// (setting a variable while another thread reads the environment is
/// not sound).
pub fn apply(profile: Profile) -> Result<(), String> {
    let changes = plan(&profile, |name| std::env::var(name).ok())?;
    for (var, value) in &changes {
        // SAFETY: `main` calls this before any other thread exists, so
        // nothing reads the environment meanwhile.
        #[allow(unsafe_code, reason = "set before any thread starts, see above")]
        unsafe {
            match value {
                Some(v) => std::env::set_var(var, v),
                None => std::env::remove_var(var),
            }
        }
    }
    let _ = CURRENT.set(profile);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |name| {
            pairs
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
        }
    }

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn profile_names_are_safe_folder_names() {
        for ok in ["dev-home", "a", "test_2", "0"] {
            assert!(check_name(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            ".",
            "..",
            "../x",
            "a/b",
            "-x",
            "_x",
            "Dev",
            "a b",
            "é",
            &"x".repeat(MAX_NAME + 1),
        ] {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_flag_wins_over_the_environment_and_default_is_the_fallback() {
        let none = env(&[]);
        assert!(named(&args(&[]), &none).unwrap().is_default());
        let from_env = env(&[(ENV, "lab")]);
        assert_eq!(named(&args(&[]), &from_env).unwrap().name(), "lab");
        assert_eq!(
            named(&args(&["--profile", "dev-home"]), &from_env)
                .unwrap()
                .name(),
            "dev-home"
        );
        assert!(named(&args(&["--profile"]), &none).is_err());
        assert!(named(&args(&["--profile", "../real"]), &none).is_err());
        assert!(named(&args(&[]), env(&[(ENV, "Bad/Name")])).is_err());
        // After `--`, a file named like the flag is a file.
        assert!(
            named(&args(&["--", "--profile", "x"]), &none)
                .unwrap()
                .is_default()
        );
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    #[test]
    fn a_profile_moves_the_four_xdg_folders_under_helios_profiles() {
        let e = env(&[("HOME", "/home/me"), ("XDG_CONFIG_HOME", "/cfg")]);
        let p = Profile::new("dev-home").unwrap();
        let changes = plan(&p, &e).unwrap();
        let after = overlaid(&changes, &e);
        assert_eq!(
            after("XDG_CONFIG_HOME").as_deref(),
            Some("/cfg/helios-profiles/dev-home")
        );
        assert_eq!(
            after("XDG_DATA_HOME").as_deref(),
            Some("/home/me/.local/share/helios-profiles/dev-home")
        );
        assert_eq!(
            after("XDG_STATE_HOME").as_deref(),
            Some("/home/me/.local/state/helios-profiles/dev-home")
        );
        assert_eq!(
            after("XDG_CACHE_HOME").as_deref(),
            Some("/home/me/.cache/helios-profiles/dev-home")
        );
        assert_eq!(after(ENV).as_deref(), Some("dev-home"));
        // Helios's own folders, as its helpers derive them.
        assert_eq!(
            crate::platform::data_dir_with(&after),
            Some(PathBuf::from(
                "/home/me/.local/share/helios-profiles/dev-home/helios"
            ))
        );
        // The base values are kept: an unset variable as empty.
        assert_eq!(
            after("HELIOS_PROFILE_BASE_XDG_CONFIG_HOME").as_deref(),
            Some("/cfg")
        );
        assert_eq!(
            after("HELIOS_PROFILE_BASE_XDG_DATA_HOME").as_deref(),
            Some("")
        );
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    #[test]
    fn applying_a_profile_again_or_another_one_derives_from_the_same_base() {
        let e = env(&[("HOME", "/home/me"), ("XDG_CONFIG_HOME", "/cfg")]);
        let first = plan(&Profile::new("a").unwrap(), &e).unwrap();
        let once = overlaid(&first, &e);
        let again = plan(&Profile::new("a").unwrap(), &once).unwrap();
        assert_eq!(first, again);
        let other = plan(&Profile::new("b").unwrap(), &once).unwrap();
        let b = overlaid(&other, &once);
        assert_eq!(
            b("XDG_CONFIG_HOME").as_deref(),
            Some("/cfg/helios-profiles/b")
        );
        // Back to the default: the base values return, the marks go.
        let back = plan(&Profile::default_profile(), &once).unwrap();
        let d = overlaid(&back, &once);
        assert_eq!(d("XDG_CONFIG_HOME").as_deref(), Some("/cfg"));
        assert_eq!(d("XDG_DATA_HOME"), None);
        assert_eq!(d("HELIOS_PROFILE_BASE_XDG_CONFIG_HOME"), None);
        assert_eq!(d(ENV), None);
    }

    #[test]
    fn a_profile_other_than_the_default_is_named_in_the_title() {
        use crate::shell::titled_with;
        assert_eq!(titled_with("", None), "Helios");
        assert_eq!(titled_with("Trip", None), "Trip — Helios");
        assert_eq!(titled_with("Trip", Some("test")), "Trip — Helios [test]");
        // This process runs on the default profile: nothing shown.
        assert_eq!(shown_name(), None);
    }

    #[test]
    fn the_default_profile_changes_nothing() {
        let e = env(&[("HOME", "/home/me"), ("XDG_CONFIG_HOME", "/cfg")]);
        assert!(plan(&Profile::default_profile(), &e).unwrap().is_empty());
    }
}
