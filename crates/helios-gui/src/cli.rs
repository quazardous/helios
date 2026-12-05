//! `helios-gui`'s command line, checked before anything opens: `--help`
//! and `--version` print and end, an unknown flag ends with the usage and
//! exit code 2. Nothing here opens a window or touches a folder, so a
//! mistyped flag can never start Helios on the real data.
//!
//! What the desktop passes stays accepted: files and `file://` URIs (the
//! desktop file's `%U`), `helios:` links, `--new-instance`.

/// Flags followed by one value.
pub const VALUED: [&str; 8] = [
    "--vault",
    "--library-root",
    "--node",
    "--token-file",
    "--image",
    crate::data_profile::FLAG,
    crate::mask_display::FLAG,
    crate::workshops::SET_FLAG,
];

/// Flags taking no value.
pub const SWITCHES: [&str; 1] = [crate::platform::NEW_INSTANCE];

/// The usage `--help` prints, and an error prints after itself.
pub const USAGE: &str = "\
Usage: helios-gui [OPTIONS] [FILE | WORKSPACE | helios:LINK]...

Opens Helios. Files and file:// URIs open as images, a workspace folder
opens in its window, helios: links follow their action.

Options:
  --profile NAME         Run on the profile NAME: its own settings, layout,
                         caches, logs and library (also HELIOS_PROFILE).
                         'default' is Helios's usual folders.
  --library-root DIR     Open the library in DIR (also HELIOS_LIBRARY_ROOT).
  --vault FILE           Open the catalogue FILE.
  --image FILE           Open FILE in the viewport.
  --new-instance         Open a window of its own, not handed to a running Helios.
  --node NAME=INSPECT[,CONTROL]
                         Follow a remote node (repeatable).
  --token-file FILE      The token for --node (else HELIOS_TOKEN).
  --set KEY=VALUE        A setting for this run only (repeatable).
  --mask-display MODE    How masks show from the start.
  --snapshot TARGET OUT  Render TARGET to the picture OUT and exit.
  -h, --help             Print this help and exit.
  -V, --version          Print the version and exit.
  --                     What follows is files, even when it starts with '-'.
";

/// What a command line asks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    /// Print [`USAGE`], exit 0.
    Help,
    /// Print the version, exit 0.
    Version,
    /// Start Helios with these arguments.
    Run,
}

/// Checks `args` (without the program's name). `--help` wins over
/// everything after it is seen, and so does `--version`; a flag Helios
/// does not know, or one missing its value, is an error naming it.
pub fn parse(args: &[String]) -> Result<Asked, String> {
    let mut i = 0;
    let mut version = false;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--" => break,
            "-h" | "--help" => return Ok(Asked::Help),
            "-V" | "--version" => version = true,
            "--snapshot" => {
                if i + 2 >= args.len() {
                    return Err("--snapshot takes a TARGET and an OUT file".into());
                }
                i += 2;
            }
            _ if VALUED.contains(&a) => {
                if i + 1 >= args.len() {
                    return Err(format!("{a} takes a value"));
                }
                i += 1;
            }
            _ if SWITCHES.contains(&a) => {}
            // What macOS's Finder passed to programs it started (a
            // process serial number), on the systems that still do.
            _ if a.starts_with("-psn_") => {}
            _ if a.starts_with('-') && a.len() > 1 => {
                return Err(format!("unknown option {a}"));
            }
            _ => {}
        }
        i += 1;
    }
    Ok(if version { Asked::Version } else { Asked::Run })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn help_and_version_are_asked_anywhere() {
        assert_eq!(parse(&args(&["--help"])), Ok(Asked::Help));
        assert_eq!(parse(&args(&["-h"])), Ok(Asked::Help));
        assert_eq!(parse(&args(&["--profile", "x", "--help"])), Ok(Asked::Help));
        assert_eq!(parse(&args(&["--version"])), Ok(Asked::Version));
        assert_eq!(parse(&args(&["-V"])), Ok(Asked::Version));
        // Help even next to an unknown flag seen after it.
        assert_eq!(parse(&args(&["--help", "--nope"])), Ok(Asked::Help));
    }

    #[test]
    fn an_unknown_flag_is_refused() {
        assert_eq!(
            parse(&args(&["--nope"])),
            Err("unknown option --nope".into())
        );
        assert!(parse(&args(&["photo.jpg", "-x"])).is_err());
        assert!(parse(&args(&["--profile"])).is_err());
        assert!(parse(&args(&["--snapshot", "t"])).is_err());
        // A flag's value is not read as a flag.
        assert_eq!(parse(&args(&["--set", "--odd=1"])), Ok(Asked::Run));
    }

    #[test]
    fn what_the_desktop_passes_is_accepted() {
        for line in [
            vec![],
            vec!["--new-instance"],
            vec![
                "--new-instance",
                "file:///home/me/a%20b.jpg",
                "/home/me/c.nef",
            ],
            vec!["helios://open?path=/x"],
            vec!["-"],
            vec!["--", "-odd-name.jpg"],
            vec![
                "--profile",
                "dev-home",
                "--library-root",
                "/l",
                "--new-instance",
            ],
            vec![
                "--vault",
                "v.db",
                "--image",
                "i.jpg",
                "--mask-display",
                "grey",
            ],
            vec!["--node", "n=tcp://h:1", "--token-file", "t", "--set", "a=b"],
            vec!["--snapshot", "library", "out.png"],
            vec!["-psn_0_12345"],
        ] {
            assert_eq!(parse(&args(&line)), Ok(Asked::Run), "{line:?}");
        }
    }
}
