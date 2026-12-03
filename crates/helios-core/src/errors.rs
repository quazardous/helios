//! The error vocabulary: what a failure from the system (a file, a disk,
//! the network, an account) means to the user, in their words.
//!
//! A library's error is English and technical ("connect: No route to host
//! (os error 113)"). Placed as is inside a translated sentence, it leaves
//! English in the middle of French and tells the user nothing they can
//! act on. [`Explained`] reads the error instead: it recognises the
//! common causes ([`Cause`]: a file not found, no permission, a full or
//! read-only disk, a computer out of reach, a refused connection, a
//! sign-in refused…), and gives the **reason** and the **hint** as
//! [`Message`]s (translated), and the technical chain as **details**
//! (English, copyable, redacted: the home folder written `~`, no secret).
//!
//! ```
//! use helios_core::errors::{Cause, Explained};
//!
//! let e = Explained::of_text("cannot enrol with cloudy: connect: No route to host (os error 113)");
//! assert_eq!(e.cause, Some(Cause::Unreachable));
//! assert_eq!(e.reason.key, "errors-unreachable");
//! assert!(e.details.contains("No route to host"));
//! ```
//!
//! An error the vocabulary does not know keeps its own text as its reason
//! (shown as is) and has no hint: the caller's headline still says what
//! failed.

use std::io;
use std::path::Path;

use crate::Message;

/// A cause of failure the user can understand and act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cause {
    /// A file or folder is not there.
    NotFound,
    /// The system refuses to read or write there.
    PermissionDenied,
    /// The disk or card is read-only.
    ReadOnly,
    /// The disk is full (or the account's quota on it).
    DiskFull,
    /// A file of that name is there already.
    AlreadyExists,
    /// The network found no route to the other computer.
    Unreachable,
    /// The other computer refused the connection.
    Refused,
    /// The other computer did not answer in time.
    TimedOut,
    /// The connection was cut on the way.
    ConnectionLost,
    /// The other computer's name is unknown to the network.
    UnknownHost,
    /// A sign-in is missing, refused or expired.
    Auth,
}

impl Cause {
    /// Every cause, in the order they are recognised.
    pub const ALL: [Cause; 11] = [
        Cause::Unreachable,
        Cause::Refused,
        Cause::TimedOut,
        Cause::ConnectionLost,
        Cause::UnknownHost,
        Cause::Auth,
        Cause::DiskFull,
        Cause::ReadOnly,
        Cause::PermissionDenied,
        Cause::AlreadyExists,
        Cause::NotFound,
    ];

    /// The cause of an io error, by its kind.
    pub fn of_io(e: &io::Error) -> Option<Cause> {
        use io::ErrorKind as K;
        let cause = match e.kind() {
            K::NotFound => Cause::NotFound,
            K::PermissionDenied => Cause::PermissionDenied,
            K::ReadOnlyFilesystem => Cause::ReadOnly,
            K::StorageFull | K::QuotaExceeded => Cause::DiskFull,
            K::AlreadyExists => Cause::AlreadyExists,
            K::HostUnreachable | K::NetworkUnreachable | K::NetworkDown => Cause::Unreachable,
            K::ConnectionRefused => Cause::Refused,
            K::TimedOut => Cause::TimedOut,
            K::ConnectionReset | K::ConnectionAborted | K::BrokenPipe | K::NotConnected => {
                Cause::ConnectionLost
            }
            // The kind says nothing more: an error wrapping one, or a text.
            _ => return Cause::of_text(&e.to_string()),
        };
        Some(cause)
    }

    /// The cause an error's text names: the system's own words, as Rust,
    /// the C library and Windows write them (in English), wherever they
    /// sit in a chain ("cannot enrol with cloudy: connect: No route to
    /// host (os error 113)").
    pub fn of_text(text: &str) -> Option<Cause> {
        let text = text.to_ascii_lowercase();
        Cause::ALL
            .into_iter()
            .find(|c| c.phrases().iter().any(|p| text.contains(p)))
    }

    /// The cause of an error or of one of its sources, outermost first:
    /// an io error by its kind, any other by its text.
    pub fn of_error(err: &(dyn std::error::Error + 'static)) -> Option<Cause> {
        let mut next = Some(err);
        while let Some(e) = next {
            let found = match e.downcast_ref::<io::Error>() {
                Some(io) => Cause::of_io(io),
                None => Cause::of_text(&e.to_string()),
            };
            if found.is_some() {
                return found;
            }
            next = e.source();
        }
        None
    }

    /// The system's words for this cause, lower case.
    fn phrases(self) -> &'static [&'static str] {
        match self {
            Cause::Unreachable => &[
                "no route to host",
                "network is unreachable",
                "host is down",
                "host unreachable",
                "network unreachable",
                "network is down",
                "unreachable network",
                "unreachable host",
            ],
            Cause::Refused => &["connection refused", "actively refused"],
            Cause::TimedOut => &["timed out", "timeout", "did not properly respond"],
            Cause::ConnectionLost => &[
                "connection reset",
                "connection aborted",
                "broken pipe",
                "forcibly closed",
                "not connected",
            ],
            Cause::UnknownHost => &[
                "failed to lookup address",
                "name or service not known",
                "nodename nor servname",
                "no such host is known",
                "temporary failure in name resolution",
                "dns error",
            ],
            Cause::Auth => &[
                "unauthorized",
                "unauthorised",
                "forbidden",
                "invalid_grant",
                "invalid_token",
                "authentication failed",
                "token has expired",
                "token expired",
                "not authorized",
            ],
            Cause::DiskFull => &[
                "no space left on device",
                "disk quota exceeded",
                "not enough space on the disk",
                "disk is full",
                "storage full",
            ],
            Cause::ReadOnly => &[
                "read-only file system",
                "write-protected",
                "read-only filesystem",
            ],
            Cause::PermissionDenied => &[
                "permission denied",
                "access is denied",
                "operation not permitted",
            ],
            Cause::AlreadyExists => &["file exists", "already exists"],
            Cause::NotFound => &[
                "no such file or directory",
                "cannot find the file",
                "cannot find the path",
                "entity not found",
            ],
        }
    }

    /// Why it failed, in the user's words.
    pub fn reason(self) -> Message {
        match self {
            Cause::NotFound => Message::new("errors-not-found", "The file or folder is not there."),
            Cause::PermissionDenied => Message::new(
                "errors-permission-denied",
                "The system does not allow Helios to read or write there.",
            ),
            Cause::ReadOnly => Message::new("errors-read-only", "The disk is read-only."),
            Cause::DiskFull => Message::new("errors-disk-full", "The disk is full."),
            Cause::AlreadyExists => Message::new(
                "errors-already-exists",
                "A file of the same name is already there.",
            ),
            Cause::Unreachable => Message::new(
                "errors-unreachable",
                "The network found no route to the other computer.",
            ),
            Cause::Refused => Message::new(
                "errors-refused",
                "The other computer refused the connection.",
            ),
            Cause::TimedOut => Message::new(
                "errors-timed-out",
                "The other computer did not answer in time.",
            ),
            Cause::ConnectionLost => {
                Message::new("errors-connection-lost", "The connection was cut.")
            }
            Cause::UnknownHost => Message::new(
                "errors-unknown-host",
                "The network does not know the other computer's name.",
            ),
            Cause::Auth => Message::new(
                "errors-auth",
                "The access was refused: the sign-in is missing or expired.",
            ),
        }
    }

    /// What the user can do about it, in one sentence.
    pub fn hint(self) -> Message {
        match self {
            Cause::NotFound => Message::new(
                "errors-not-found-hint",
                "Check that the disk holding it is plugged in, and that it was not moved or deleted.",
            ),
            Cause::PermissionDenied => Message::new(
                "errors-permission-denied-hint",
                "Check the folder's permissions, or choose a folder you own.",
            ),
            Cause::ReadOnly => Message::new(
                "errors-read-only-hint",
                "Choose another folder, or unlock the disk or card.",
            ),
            Cause::DiskFull => Message::new(
                "errors-disk-full-hint",
                "Free some space on it, or choose another disk.",
            ),
            Cause::AlreadyExists => Message::new(
                "errors-already-exists-hint",
                "Choose another name or folder.",
            ),
            Cause::Unreachable => Message::new(
                "errors-unreachable-hint",
                "Check that the other computer is on and on the same network.",
            ),
            Cause::Refused => Message::new(
                "errors-refused-hint",
                "Check that Helios runs on the other computer, then try again.",
            ),
            Cause::TimedOut => Message::new(
                "errors-timed-out-hint",
                "Check that the other computer is on and the network works, then try again.",
            ),
            Cause::ConnectionLost => Message::new(
                "errors-connection-lost-hint",
                "Try again; if it keeps happening, check the network.",
            ),
            Cause::UnknownHost => Message::new(
                "errors-unknown-host-hint",
                "Check the computer's name or address, and the network.",
            ),
            Cause::Auth => Message::new(
                "errors-auth-hint",
                "Sign in again, or check the account's access.",
            ),
        }
    }
}

/// A failure explained: its cause when known, the reason and the hint
/// for the user, the technical chain for a bug report.
#[derive(Clone, Debug, PartialEq)]
pub struct Explained {
    pub cause: Option<Cause>,
    /// Why, in the user's words; an unknown error's own text otherwise
    /// (redacted, shown as is).
    pub reason: Message,
    /// What to do, when the cause is known.
    pub hint: Option<Message>,
    /// The technical chain, English, one cause per line, redacted.
    pub details: String,
}

impl Explained {
    /// An error told as text (a chain joined by `: `, a node's answer).
    pub fn of_text(text: &str) -> Self {
        Self::new(Cause::of_text(text), redact_current(text))
    }

    /// An error and its sources.
    pub fn of_error(err: &(dyn std::error::Error + 'static)) -> Self {
        Self::new(Cause::of_error(err), details_from(err))
    }

    fn new(cause: Option<Cause>, details: String) -> Self {
        Explained {
            cause,
            reason: cause.map_or_else(
                || Message::plain(details.replace('\n', ": ")),
                Cause::reason,
            ),
            hint: cause.map(Cause::hint),
            details,
        }
    }

    /// The reason then the hint, as one message: what a sentence places
    /// after its headline ("cloudy was not added: { $reason }").
    pub fn sentence(&self) -> Message {
        match &self.hint {
            Some(hint) => Message::new("errors-reason-hint", "{ $reason } { $hint }")
                .with("reason", self.reason.clone())
                .with("hint", hint.clone()),
            None => self.reason.clone(),
        }
    }
}

/// The technical chain of `err`, for a notice's or a report's details:
/// the error then each source, one per line, redacted as a bug report
/// is ([`redact`]: the home folder written `~`, no secret).
pub fn details_from(err: &(dyn std::error::Error + 'static)) -> String {
    let mut lines = Vec::new();
    let mut next = Some(err);
    while let Some(e) = next {
        lines.push(redact_current(&e.to_string()));
        next = e.source();
    }
    lines.join("\n")
}

/// `text` redacted against this process's environment (its home folder,
/// its secrets).
fn redact_current(text: &str) -> String {
    let vars: Vec<(String, String)> = std::env::vars().collect();
    let home = std::env::home_dir().filter(|h| h.is_absolute() && h.parent().is_some());
    redact(text, home.as_deref(), &secrets(&vars))
}

/// The values of `vars` never to copy: those of variables that hold a
/// secret ([`secret_name`]), 8 characters or more.
pub fn secrets(vars: &[(String, String)]) -> Vec<String> {
    vars.iter()
        .filter(|(n, v)| secret_name(n) && v.trim().len() >= 8)
        .map(|(_, v)| v.trim().to_string())
        .collect()
}

/// A variable whose value is a secret, or close enough to one never to be
/// copied: tokens, client ids and secrets, keys, passwords.
pub fn secret_name(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    [
        "TOKEN",
        "SECRET",
        "CLIENT_ID",
        "PASSWORD",
        "PASSWD",
        "KEY",
        "CREDENTIAL",
        "AUTH",
    ]
    .iter()
    .any(|s| n.contains(s))
}

/// `text` on one line, the home folder `home` written `~` and none of
/// `secrets`: what a bug report or a notice's details may carry.
pub fn redact(text: &str, home: Option<&Path>, secrets: &[String]) -> String {
    let mut out = text.replace(['\n', '\r'], " ");
    for s in secrets {
        out = out.replace(s.as_str(), "[redacted]");
    }
    if let Some(home) = home {
        out = redact_home(&out, home);
    }
    out
}

fn redact_home(text: &str, home: &Path) -> String {
    let home = home.to_string_lossy();
    let home = home.trim_end_matches(['/', '\\']);
    if home.is_empty() {
        return text.to_string();
    }
    // Only the whole folder: `/home/ann` in `/home/ann/x`, not in
    // `/home/anna`.
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(home) {
        let after = &rest[at + home.len()..];
        out.push_str(&rest[..at]);
        if after.is_empty() || after.starts_with(['/', '\\', ' ', '"', '\'', ')', ',', ':']) {
            out.push('~');
        } else {
            out.push_str(home);
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn io(kind: io::ErrorKind) -> io::Error {
        io::Error::from(kind)
    }

    #[test]
    fn each_io_kind_has_its_cause() {
        use io::ErrorKind as K;
        let cases = [
            (K::NotFound, Cause::NotFound),
            (K::PermissionDenied, Cause::PermissionDenied),
            (K::ReadOnlyFilesystem, Cause::ReadOnly),
            (K::StorageFull, Cause::DiskFull),
            (K::QuotaExceeded, Cause::DiskFull),
            (K::AlreadyExists, Cause::AlreadyExists),
            (K::HostUnreachable, Cause::Unreachable),
            (K::NetworkUnreachable, Cause::Unreachable),
            (K::ConnectionRefused, Cause::Refused),
            (K::TimedOut, Cause::TimedOut),
            (K::ConnectionReset, Cause::ConnectionLost),
            (K::BrokenPipe, Cause::ConnectionLost),
        ];
        for (kind, cause) in cases {
            assert_eq!(Cause::of_io(&io(kind)), Some(cause), "{kind:?}");
        }
        assert_eq!(Cause::of_io(&io(K::InvalidData)), None);
    }

    #[test]
    fn the_systems_words_are_recognised_inside_a_chain() {
        let cases = [
            (
                "cannot enrol with cloudy: connect 192.168.1.12:7443: No route to host (os error 113)",
                Cause::Unreachable,
            ),
            ("Network is unreachable (os error 101)", Cause::Unreachable),
            ("Connection refused (os error 111)", Cause::Refused),
            (
                "No connection could be made because the target machine actively refused it. (os error 10061)",
                Cause::Refused,
            ),
            ("nodes.add: timed out after 10 s", Cause::TimedOut),
            (
                "Connection reset by peer (os error 104)",
                Cause::ConnectionLost,
            ),
            (
                "failed to lookup address information: Name or service not known",
                Cause::UnknownHost,
            ),
            ("google: 401 Unauthorized", Cause::Auth),
            ("token: invalid_grant", Cause::Auth),
            (
                "write /mnt/usb/a.jpg: No space left on device (os error 28)",
                Cause::DiskFull,
            ),
            ("Read-only file system (os error 30)", Cause::ReadOnly),
            (
                "open /photos: Permission denied (os error 13)",
                Cause::PermissionDenied,
            ),
            ("Access is denied. (os error 5)", Cause::PermissionDenied),
            ("File exists (os error 17)", Cause::AlreadyExists),
            ("No such file or directory (os error 2)", Cause::NotFound),
            (
                "The system cannot find the path specified. (os error 3)",
                Cause::NotFound,
            ),
        ];
        for (text, cause) in cases {
            assert_eq!(Cause::of_text(text), Some(cause), "{text}");
        }
        assert_eq!(Cause::of_text("the library keeps another id"), None);
    }

    #[test]
    fn a_wrapped_io_error_is_found_in_the_sources() {
        #[derive(Debug)]
        struct Wrap(io::Error);
        impl std::fmt::Display for Wrap {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("cannot copy the photo")
            }
        }
        impl std::error::Error for Wrap {
            fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
                Some(&self.0)
            }
        }
        let e = Wrap(io(io::ErrorKind::StorageFull));
        assert_eq!(Cause::of_error(&e), Some(Cause::DiskFull));
        let explained = Explained::of_error(&e);
        assert_eq!(explained.reason.key, "errors-disk-full");
        assert_eq!(
            explained.hint.map(|h| h.key).as_deref(),
            Some("errors-disk-full-hint")
        );
        assert!(
            explained.details.starts_with("cannot copy the photo\n"),
            "{}",
            explained.details
        );
    }

    #[test]
    fn every_cause_has_a_keyed_reason_and_hint() {
        let mut keys = std::collections::BTreeSet::new();
        for c in Cause::ALL {
            let (reason, hint) = (c.reason(), c.hint());
            assert!(reason.key.starts_with("errors-") && hint.key.starts_with("errors-"));
            assert!(keys.insert(reason.key) && keys.insert(hint.key), "{c:?}");
        }
    }

    #[test]
    fn an_unknown_error_keeps_its_text_and_has_no_hint() {
        let e = Explained::of_text("the library keeps another id");
        assert_eq!(e.cause, None);
        assert!(!e.reason.is_keyed());
        assert_eq!(e.reason.english, "the library keeps another id");
        assert_eq!(e.sentence(), e.reason);
        let known = Explained::of_text("Connection refused (os error 111)");
        let s = known.sentence();
        assert_eq!(s.key, "errors-reason-hint");
        assert_eq!(
            s.english,
            "The other computer refused the connection. Check that Helios runs on the other computer, then try again."
        );
    }

    #[test]
    fn redaction_hides_the_home_folder_and_secrets() {
        let secrets = secrets(&[
            ("HELIOS_TOKEN".into(), "abcdefgh1234".into()),
            ("PATH".into(), "/usr/bin:/bin".into()),
        ]);
        let home = Path::new("/home/ann");
        let out = redact(
            "open /home/ann/x with abcdefgh1234, not /home/anna\nnext",
            Some(home),
            &secrets,
        );
        assert_eq!(out, "open ~/x with [redacted], not /home/anna next");
    }

    #[test]
    fn a_windows_home_folder_is_written_as_a_tilde() {
        let home = Path::new(r"C:\Users\ann");
        assert_eq!(
            redact(
                r"C:\Users\ann\Pictures\a.raw: unreadable, C:\Users\anna kept",
                Some(home),
                &[],
            ),
            r"~\Pictures\a.raw: unreadable, C:\Users\anna kept"
        );
        assert_eq!(
            redact(r"in C:\Users\ann", Some(Path::new(r"C:\Users\ann\")), &[]),
            "in ~"
        );
    }
}
