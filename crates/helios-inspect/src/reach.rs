//! How one node reaches another (`docs/design/network-backup.md`,
//! section 11): a node's command socket on this machine, or one on
//! another machine through an SSH tunnel, or another machine's TLS port.
//!
//! - `/path/to/node.sock` (or `local:/path/to/node.sock`): a Unix socket
//!   here;
//! - `ssh://[user@]host[:port]/path/to/node.sock`: the Unix socket at
//!   that path on `host`, forwarded here by the system `ssh` binary
//!   (`ssh -N -L <here.sock>:<there.sock>`). The user's ssh config, keys
//!   and agent are used as they are; Helios never sees nor stores a
//!   password or a key, and `BatchMode` makes ssh fail rather than ask;
//! - `tls://host:port`: the node's TLS port (`helios-node --listen`),
//!   its certificate pinned by fingerprint when the node is paired.
//!
//! Each form names its transport by [`Reach::scheme`]: the node core
//! keeps one driver per scheme.
//!
//! The program run is `ssh`, or the one [`SSH_ENV`] names (a wrapper,
//! or a test's stand-in).

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// The environment variable naming the ssh program to run.
pub const SSH_ENV: &str = "HELIOS_SSH";

const SSH: &str = "ssh://";
const TLS: &str = "tls://";
const LOCAL: &str = "local:";

/// Where another node is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reach {
    /// A Unix socket on this machine.
    Local(PathBuf),
    /// A Unix socket on another machine, through SSH.
    Ssh {
        user: Option<String>,
        host: String,
        port: Option<u16>,
        socket: PathBuf,
    },
    /// Another machine's TLS port.
    Tls { host: String, port: u16 },
}

impl Reach {
    /// The transport's name: `local`, `ssh` or `tls`.
    pub fn scheme(&self) -> &'static str {
        match self {
            Reach::Local(_) => "local",
            Reach::Ssh { .. } => "ssh",
            Reach::Tls { .. } => "tls",
        }
    }

    /// `ssh://[user@]host[:port]/path`, `tls://host:port`, or an absolute
    /// socket path (`local:` before it is taken too).
    ///
    /// # Errors
    /// Any other form, with the forms taken.
    pub fn parse(text: &str) -> Result<Self, String> {
        let forms = "a socket path (/path/node.sock), ssh://[user@]host[:port]/path/node.sock \
                     or tls://host:port";
        if let Some(rest) = text.strip_prefix(TLS) {
            let (host, port) = rest
                .rsplit_once(':')
                .ok_or_else(|| format!("`{text}` names no port: {forms}"))?;
            let port = port
                .parse::<u16>()
                .ok()
                .filter(|p| *p != 0)
                .ok_or_else(|| format!("`{text}`: `{port}` is not a port"))?;
            let host = host
                .strip_prefix('[')
                .and_then(|h| h.strip_suffix(']'))
                .unwrap_or(host);
            if host.is_empty()
                || host.starts_with('-')
                || host.chars().any(|c| c.is_whitespace() || c == '/')
            {
                return Err(format!("`{text}` names no host: {forms}"));
            }
            return Ok(Reach::Tls {
                host: host.to_string(),
                port,
            });
        }
        let Some(rest) = text.strip_prefix(SSH) else {
            if text.starts_with("tcp://") {
                return Err(format!(
                    "`{text}`: a node links to another's Unix socket, here or over SSH, \
                     or to its TLS port: {forms}"
                ));
            }
            let text = text.strip_prefix(LOCAL).unwrap_or(text);
            let path = PathBuf::from(text);
            if !path.is_absolute() {
                return Err(format!("`{text}` is not {forms}"));
            }
            return Ok(Reach::Local(path));
        };
        let Some(slash) = rest.find('/') else {
            return Err(format!("`{text}` names no socket path: {forms}"));
        };
        let (authority, socket) = rest.split_at(slash);
        let (user, host_port) = match authority.rsplit_once('@') {
            Some((user, hp)) => (Some(user.to_string()), hp),
            None => (None, authority),
        };
        let (host, port) = match host_port.rsplit_once(':') {
            Some((host, port)) => (
                host,
                Some(
                    port.parse::<u16>()
                        .map_err(|_| format!("`{text}`: `{port}` is not a port"))?,
                ),
            ),
            None => (host_port, None),
        };
        let bad =
            |s: &str| s.is_empty() || s.starts_with('-') || s.chars().any(char::is_whitespace);
        if bad(host) || user.as_deref().is_some_and(bad) {
            return Err(format!("`{text}` names no host: {forms}"));
        }
        if socket.len() < 2 {
            return Err(format!("`{text}` names no socket path: {forms}"));
        }
        Ok(Reach::Ssh {
            user,
            host: host.to_string(),
            port,
            socket: PathBuf::from(socket),
        })
    }

    /// The arguments given to ssh to forward `here` to the remote socket
    /// (none for a local socket).
    pub fn ssh_args(&self, here: &Path) -> Option<Vec<String>> {
        let Reach::Ssh {
            user,
            host,
            port,
            socket,
        } = self
        else {
            return None;
        };
        let mut args: Vec<String> = [
            "-N",
            "-T",
            // Never ask for a password: the user's keys and agent, or fail.
            "-o",
            "BatchMode=yes",
            // A forward that cannot be set up ends ssh at once.
            "-o",
            "ExitOnForwardFailure=yes",
            "-o",
            "StreamLocalBindUnlink=yes",
            // A dead link is noticed in about 30 s.
            "-o",
            "ServerAliveInterval=15",
            "-o",
            "ServerAliveCountMax=2",
        ]
        .map(String::from)
        .into();
        if let Some(port) = port {
            args.extend(["-p".into(), port.to_string()]);
        }
        args.extend([
            "-L".into(),
            format!("{}:{}", here.display(), socket.display()),
        ]);
        args.push(match user {
            Some(user) => format!("{user}@{host}"),
            None => host.clone(),
        });
        Some(args)
    }
}

impl std::fmt::Display for Reach {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Reach::Local(path) => write!(f, "{}", path.display()),
            Reach::Ssh {
                user,
                host,
                port,
                socket,
            } => {
                write!(f, "{SSH}")?;
                if let Some(user) = user {
                    write!(f, "{user}@")?;
                }
                write!(f, "{host}")?;
                if let Some(port) = port {
                    write!(f, ":{port}")?;
                }
                write!(f, "{}", socket.display())
            }
            Reach::Tls { host, port } if host.contains(':') => write!(f, "{TLS}[{host}]:{port}"),
            Reach::Tls { host, port } => write!(f, "{TLS}{host}:{port}"),
        }
    }
}

/// An ssh process forwarding a local socket to a remote node's socket;
/// ended when dropped.
pub struct Tunnel {
    child: Child,
    here: PathBuf,
    errors: Arc<Mutex<String>>,
}

impl Tunnel {
    /// Starts ssh for `reach`, forwarding `here`, and waits (at most
    /// `within`) until the forwarded socket exists.
    ///
    /// # Errors
    /// `reach` is not over SSH, ssh could not start, ended (its message),
    /// or did not set the forward up in time.
    pub fn open(reach: &Reach, here: &Path, within: Duration) -> io::Result<Tunnel> {
        let args = reach.ssh_args(here).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "a local socket needs no tunnel",
            )
        })?;
        let _ = std::fs::remove_file(here);
        let program = std::env::var_os(SSH_ENV).unwrap_or_else(|| "ssh".into());
        let mut child = Command::new(&program)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", program.display())))?;
        // What ssh says, kept for the reason it ended.
        let errors = Arc::new(Mutex::new(String::new()));
        if let Some(mut stderr) = child.stderr.take() {
            let errors = errors.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 512];
                while let Ok(n) = stderr.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let mut kept = errors.lock().unwrap_or_else(PoisonError::into_inner);
                    kept.push_str(&String::from_utf8_lossy(&buf[..n]));
                    let cut = kept.len().saturating_sub(2048);
                    let cut = kept.floor_char_boundary(cut);
                    kept.drain(..cut);
                }
            });
        }
        let mut tunnel = Tunnel {
            child,
            here: here.to_path_buf(),
            errors,
        };
        let deadline = Instant::now() + within;
        loop {
            if !tunnel.alive() {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionRefused,
                    format!("ssh ended: {}", tunnel.said()),
                ));
            }
            if here.exists() {
                return Ok(tunnel);
            }
            if Instant::now() > deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("ssh set no forward up in {within:?}: {}", tunnel.said()),
                ));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Whether ssh still runs.
    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// The forwarded socket, here.
    pub fn here(&self) -> &Path {
        &self.here
    }

    /// What ssh last said on its error output.
    pub fn said(&self) -> String {
        // Give the reader a moment to catch ssh's last words.
        std::thread::sleep(Duration::from_millis(30));
        let said = self.errors.lock().unwrap_or_else(PoisonError::into_inner);
        let said = said.trim();
        if said.is_empty() {
            "no message".into()
        } else {
            said.to_string()
        }
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.here);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reaches_parse_print_and_give_ssh_its_forward() {
        let reach = Reach::parse("ssh://photo@nas.example:2222/srv/helios/node.sock").unwrap();
        assert_eq!(
            reach,
            Reach::Ssh {
                user: Some("photo".into()),
                host: "nas.example".into(),
                port: Some(2222),
                socket: "/srv/helios/node.sock".into(),
            }
        );
        assert_eq!(
            reach.to_string(),
            "ssh://photo@nas.example:2222/srv/helios/node.sock"
        );
        let args = reach.ssh_args(Path::new("/run/here.sock")).unwrap();
        assert!(
            args.windows(2).any(|w| w == ["-o", "BatchMode=yes"]),
            "{args:?}"
        );
        assert!(args.windows(2).any(|w| w == ["-p", "2222"]), "{args:?}");
        assert!(
            args.windows(2)
                .any(|w| w == ["-L", "/run/here.sock:/srv/helios/node.sock"]),
            "{args:?}"
        );
        assert_eq!(args.last().unwrap(), "photo@nas.example");

        let bare = Reach::parse("ssh://nas/n.sock").unwrap();
        assert_eq!(bare.to_string(), "ssh://nas/n.sock");
        assert_eq!(
            bare.ssh_args(Path::new("/h")).unwrap().last().unwrap(),
            "nas"
        );
        assert_eq!(
            Reach::parse("/tmp/node.sock").unwrap(),
            Reach::Local("/tmp/node.sock".into())
        );
        assert!(
            Reach::parse("/tmp/node.sock")
                .unwrap()
                .ssh_args(Path::new("/h"))
                .is_none()
        );
        assert_eq!(
            Reach::parse("local:/tmp/node.sock").unwrap(),
            Reach::Local("/tmp/node.sock".into())
        );
        let tls = Reach::parse("tls://nas.example:7443").unwrap();
        assert_eq!(
            tls,
            Reach::Tls {
                host: "nas.example".into(),
                port: 7443
            }
        );
        assert_eq!(tls.scheme(), "tls");
        assert_eq!(tls.to_string(), "tls://nas.example:7443");
        assert_eq!(
            Reach::parse("tls://[::1]:7443").unwrap().to_string(),
            "tls://[::1]:7443"
        );
        assert_eq!(reach.scheme(), "ssh");
        assert_eq!(bare.scheme(), "ssh");
        for bad in [
            "tls://nas",
            "tls://nas:0",
            "tls://:7443",
            "tls://nas/x:7443",
            "relative.sock",
            "tcp://127.0.0.1:4000",
            "ssh://nas",
            "ssh://nas/",
            "ssh://-oProxyCommand=x/n.sock",
            "ssh://nas:port/n.sock",
            "ssh:///n.sock",
        ] {
            assert!(Reach::parse(bad).is_err(), "{bad} is refused");
        }
    }
}
