//! Storage › Nodes: the other nodes the library knows, and adding one
//! with its enrolment file (`docs/protocol.md`, "Enrolling with a
//! one-time file"), as commands the Settings app's page and its "Add a
//! node" form read and run, and agents too.
//!
//! - `storage.nodes` (read-only): the known nodes as rows (`/nodes`):
//!   their name, their state (online, or offline since a day) with its
//!   tone, whether they listen; and the last add's outcome (`/added`).
//! - `storage.nodes.enrolFile` (read-only, `{"enrol": PATH}`): what an
//!   enrolment file says, for the form: the node's name, its addresses,
//!   a short fingerprint, when it expires. The token is never read out:
//!   it is only checked to be there.
//! - `storage.nodes.addEnrolled` (`{"enrol": PATH}`): adds the node off
//!   the interface's thread, as a job of the jobs centre with its steps
//!   (enrolling, joining the library, first exchange, linked), each with
//!   its time limit. The node shows at once in `storage.nodes`, in its
//!   step; a refused enrolment says why, and a step failing after the
//!   enrolment leaves the node to finish adding.
//! - `storage.nodes.resumeAdd` (`{"id"}`): finishes adding a node that
//!   enrolled and stopped at a later step, with no new enrolment file.
//! - `storage.nodes.deleteFile` (`{"path"}`): deletes the enrolment file
//!   the last add left outside the temp folder (`file.left`), that one
//!   only.
//! - `storage.nodes.members` (read-only): the library's members from its
//!   admission roll (`nodes.members`) as rows (`/members`): their name,
//!   their state as an icon (a member, this node, removed), who admitted
//!   them and when in its tooltip.
//! - `storage.nodes.members.remove` (`{"vault_id"}`): removes a member
//!   from the library (`nodes.members.remove`: a signed removal record
//!   the exchange carries to every member), off the interface's thread.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use egui_pop::api::admin::model::{CellText, IconCell, Tone};
use helios_core::Message;
use helios_core::errors::Explained;
use helios_shell::commands::CommandSpec;
use serde_json::{Value, json};

use crate::admin::{Handler, Register};
use crate::link::{AddStep, Added, StorageLink};
use crate::page::day_of;

/// Lists the known nodes and the last add's outcome (read-only).
pub const NODES: &str = "storage.nodes";

/// What an enrolment file says (read-only).
pub const ENROL_FILE: &str = "storage.nodes.enrolFile";

/// Adds a node with its enrolment file.
pub const ADD_ENROLLED: &str = "storage.nodes.addEnrolled";

/// Finishes adding a node that enrolled already.
pub const RESUME_ADD: &str = "storage.nodes.resumeAdd";

/// Deletes the enrolment file the last add left.
pub const DELETE_FILE: &str = "storage.nodes.deleteFile";

/// Lists the library's members from its admission roll (read-only).
pub const MEMBERS: &str = "storage.nodes.members";

/// Removes a member from the library.
pub const REMOVE_MEMBER: &str = "storage.nodes.members.remove";

/// The enrolment file's format, as `helios_node_core::enrol` writes it.
const FILE_FORMAT: &str = "helios-enrolment";

/// The format version read here.
const FILE_VERSION: u64 = 1;

/// The extension an enrolment file is written with.
pub const EXTENSION: &str = "enrol";

/// What an enrolment file says, the token left out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Enrolment {
    pub name: String,
    pub addresses: Vec<String>,
    /// The certificate's SHA-256, in hex.
    pub fingerprint: String,
    /// When it expires, in milliseconds since the epoch.
    pub expires_at: u64,
}

impl Enrolment {
    /// The fingerprint's first 16 digits, in groups of four: enough to
    /// compare with what the node printed.
    pub fn short_fingerprint(&self) -> String {
        self.fingerprint
            .chars()
            .take(16)
            .collect::<Vec<_>>()
            .chunks(4)
            .map(|c| c.iter().collect::<String>())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Reads the enrolment file at `path`: what it says, or why it cannot
/// add a node (not readable, not an enrolment file, a format version
/// unknown here, expired, incomplete). The token is checked to be there
/// and dropped.
///
/// # Errors
/// Why the file cannot add a node, in words for the person.
pub fn read_enrolment(path: &Path) -> Result<Enrolment, Message> {
    let text = std::fs::read_to_string(path).map_err(|e| {
        Message::new(
            "gui-nodes-file-unreadable",
            "This file cannot be read: { $error }",
        )
        .with("error", e.to_string())
    })?;
    let not_one = || {
        Message::new(
            "gui-nodes-file-not-enrolment",
            "This is not an enrolment file: make one on the node with helios-node enrol",
        )
    };
    let file: Value = serde_json::from_str(&text).map_err(|_| not_one())?;
    if file["format"] != FILE_FORMAT {
        return Err(not_one());
    }
    let version = file["version"].as_u64().unwrap_or(0);
    if version != FILE_VERSION {
        return Err(Message::new(
            "gui-nodes-file-version",
            "This enrolment file's format version { $version } is unknown to this Helios: update Helios, or make the file with the same version",
        )
        .with("version", version));
    }
    let expires_at = file["expires_at"].as_u64().unwrap_or(0);
    if expires_at <= now_ms() {
        return Err(Message::new(
            "gui-nodes-file-expired",
            "This enrolment file expired: make a new one on the node",
        ));
    }
    let text_of = |key: &str| file[key].as_str().unwrap_or_default().to_string();
    let fingerprint = text_of("fingerprint");
    if text_of("token").is_empty() || fingerprint.len() != 64 || text_of("vault_id").is_empty() {
        return Err(Message::new(
            "gui-nodes-file-incomplete",
            "This enrolment file is incomplete: make a new one on the node",
        ));
    }
    Ok(Enrolment {
        name: text_of("name"),
        addresses: file["addresses"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(String::from)
            .collect(),
        fingerprint,
        expires_at,
    })
}

/// A known node's row: `id`, `name`, `reach`, `state` (as `nodes.list`
/// keeps it), `online`, `stateText` (online, or offline since a day, or
/// asleep, or refused, or not reached yet), `stateIcon` (the state as an
/// icon cell: its icon, tone and `stateText` as its tip), `tone` (`success` online, none otherwise), `listen` and
/// `listenText`.
pub fn node_row(t: &dyn Fn(Message) -> String, node: &Value) -> Value {
    let id = node["id"].as_str().unwrap_or_default();
    let state = node["state"].as_str().unwrap_or("offline");
    let online = state == "online";
    let since = node["last_seen"].as_u64().map(|ms| day_of(ms / 1000));
    // The state's icon and tone, its words the icon's tooltip and
    // accessible name: the same branch picks all three.
    let (icon, tone, state_text) = match (state, since) {
        ("online", _) => (
            "phosphor:cloud-check",
            Tone::Success,
            t(Message::new("gui-nodes-online", "Online")),
        ),
        ("asleep", Some(day)) => (
            "phosphor:moon",
            Tone::Muted,
            t(Message::new("gui-nodes-asleep", "Asleep since { $day }").with("day", day)),
        ),
        ("refused", _) => (
            "phosphor:prohibit",
            Tone::Danger,
            t(Message::new(
                "gui-nodes-refused",
                "Refused the link: it may have been set up again",
            )),
        ),
        (_, Some(day)) => (
            "phosphor:cloud-slash",
            Tone::Muted,
            t(Message::new("gui-nodes-offline", "Offline since { $day }").with("day", day)),
        ),
        (_, None) => (
            "phosphor:hourglass",
            Tone::Muted,
            t(Message::new("gui-nodes-never", "Not reached yet")),
        ),
    };
    let state_icon = IconCell::new(icon)
        .tone(tone)
        .tip(CellText::plain(&state_text));
    let listen = node["listen"] == true;
    json!({
        "id": id,
        "name": node["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(id),
        "reach": node["reach"],
        "state": state,
        "online": online,
        "stateText": state_text,
        "stateIcon": serde_json::to_value(state_icon).unwrap_or_default(),
        "tone": if online { json!("success") } else { Value::Null },
        "listen": listen,
        "listenText": if listen {
            t(Message::new("gui-nodes-listens", "Listens"))
        } else {
            String::new()
        },
    })
}

/// A member's row: `vault_id`, `name`, `stateIcon` (a member, this node,
/// or removed, as an icon cell whose tip says who admitted it and when,
/// or who removed it), `stateText` (the same words), `removed`, and
/// `removable` (a current member other than this node).
pub fn member_row(t: &dyn Fn(Message) -> String, member: &Value) -> Value {
    let vault_id = member["vault_id"].as_str().unwrap_or_default();
    let short = vault_id.get(..8).unwrap_or(vault_id);
    let name = member["name"]
        .as_str()
        .filter(|n| !n.is_empty())
        .unwrap_or(short)
        .to_string();
    let removed = member["removed"] == true;
    let own = member["self"] == true;
    let admitted = member["admitted"] == true;
    let by = member["admitted_by_name"]
        .as_str()
        .filter(|n| !n.is_empty())
        .or_else(|| member["admitted_by"].as_str())
        .unwrap_or_default()
        .to_string();
    let day = |key: &str| {
        member[key]
            .as_u64()
            .filter(|ms| *ms > 0)
            .map(|ms| day_of(ms / 1000))
    };
    let admission = match (
        member["admitted_by"] == member["vault_id"],
        day("admitted_at"),
    ) {
        (true, Some(day)) => t(Message::new(
            "gui-nodes-member-founder",
            "Founded the library on { $day }",
        )
        .with("day", day)),
        (true, None) => t(Message::new(
            "gui-nodes-member-founder-undated",
            "Founded the library",
        )),
        (false, Some(day)) => t(Message::new(
            "gui-nodes-member-admitted",
            "Admitted by { $node } on { $day }",
        )
        .with("node", by)
        .with("day", day)),
        (false, None) => t(Message::new(
            "gui-nodes-member-pending",
            "No admission received yet",
        )),
    };
    let (icon, tone, state_text) = if removed {
        let text = match day("removed_at") {
            Some(day) => t(Message::new(
                "gui-nodes-member-removed",
                "Removed from the library on { $day }",
            )
            .with("day", day)),
            None => t(Message::new(
                "gui-nodes-member-removed-undated",
                "Removed from the library",
            )),
        };
        ("phosphor:user-minus", Tone::Danger, text)
    } else if own {
        (
            "phosphor:house",
            Tone::Success,
            format!(
                "{} · {admission}",
                t(Message::new("gui-nodes-member-self", "This computer"))
            ),
        )
    } else if admitted {
        ("phosphor:user-check", Tone::Success, admission)
    } else {
        ("phosphor:hourglass", Tone::Muted, admission)
    };
    let state_icon = IconCell::new(icon)
        .tone(tone)
        .tip(CellText::plain(&state_text));
    json!({
        "vault_id": vault_id,
        "name": name,
        "stateIcon": serde_json::to_value(state_icon).unwrap_or_default(),
        "stateText": state_text,
        "removed": removed,
        "removable": admitted && !removed && !own,
    })
}

/// An add's step, in words.
pub fn step_text(t: &dyn Fn(Message) -> String, step: AddStep) -> String {
    t(match step {
        AddStep::Enrolling => Message::new("gui-nodes-step-enrolling", "Enrolling"),
        AddStep::Joining => Message::new("gui-nodes-step-joining", "Joining the library"),
        AddStep::Exchanging => Message::new("gui-nodes-step-exchanging", "First exchange"),
        AddStep::Linking => Message::new("gui-nodes-step-linking", "Linked"),
    })
}

/// The known nodes' rows, the node being added (or left to finish) in
/// its state: shown at once, before it is read back from the node.
pub fn node_rows(
    t: &dyn Fn(Message) -> String,
    nodes: &[Value],
    added: Option<&Added>,
) -> Vec<Value> {
    let mut rows: Vec<Value> = nodes.iter().map(|n| node_row(t, n)).collect();
    let (id, name, icon, tone, text, resumable) = match added {
        Some(Added::Running { name, step, id }) => (
            id.clone().unwrap_or_else(|| ADDING_ROW.to_string()),
            name.clone(),
            "phosphor:arrows-clockwise",
            Tone::Info,
            t(Message::new("gui-nodes-joining", "Joining: { $step }")
                .with("step", step_text(t, *step))),
            false,
        ),
        Some(Added::Unfinished {
            name,
            id,
            step,
            reason,
            ..
        }) => (
            id.clone(),
            name.clone(),
            "phosphor:link-break",
            Tone::Warning,
            t(Message::new(
                "gui-nodes-not-linked",
                "Not linked yet ({ $step }): { $reason }",
            )
            .with("step", step_text(t, *step))
            .with("reason", reason.clone())),
            true,
        ),
        _ => return rows,
    };
    let state_icon = IconCell::new(icon).tone(tone).tip(CellText::plain(&text));
    let at = rows
        .iter()
        .position(|r| r["id"] == id.as_str())
        .unwrap_or_else(|| {
            rows.push(json!({ "id": id, "name": name, "listen": false, "listenText": "" }));
            rows.len() - 1
        });
    let row = &mut rows[at];
    row["state"] = json!(if resumable { "unfinished" } else { "joining" });
    row["online"] = json!(false);
    row["stateText"] = json!(text);
    row["stateIcon"] = serde_json::to_value(state_icon).unwrap_or_default();
    row["tone"] = Value::Null;
    row["resumable"] = json!(resumable);
    rows
}

/// The row id of a node being enrolled, before it has its own.
const ADDING_ROW: &str = "adding";

/// The last add's outcome as one row (`/added`): `state` (`running`,
/// `added`, `refused`), `text` and `tone`, `subtitle` (what to do about
/// a failure, or where the enrolment file was left), and `left` (the
/// enrolment file kept outside the temp folder, to offer deleting it).
/// A failure's reason is told in the user's words when the error
/// vocabulary knows it ([`Explained`]), never as the system's English.
fn added_rows(t: &dyn Fn(Message) -> String, added: Option<&Added>) -> Value {
    let Some(added) = added else {
        return json!([]);
    };
    let row = match added {
        Added::Running { name, step, .. } => json!({
            "state": "running",
            "text": t(Message::new("gui-nodes-adding-step", "Adding { $node }: { $step }…")
                .with("node", name.clone())
                .with("step", step_text(t, *step))),
            "tone": "info",
            "left": Value::Null,
        }),
        Added::Unfinished {
            name, step, reason, ..
        } => json!({
            "state": "unfinished",
            "text": t(Message::new(
                "gui-nodes-add-unfinished",
                "{ $node } enrolled, not linked yet ({ $step }): { $reason }",
            )
            .with("node", name.clone())
            .with("step", step_text(t, *step))
            .with("reason", Explained::of_text(reason).reason)),
            "subtitle": hint(t, reason),
            "tone": "warning",
            "left": Value::Null,
        }),
        Added::Done { answer } => {
            let name = answer["name"].as_str().unwrap_or_default().to_string();
            let left = answer["file"]["left"].as_str().map(String::from);
            json!({
                "state": "added",
                "text": t(Message::new("gui-nodes-added", "{ $node } added").with("node", name)),
                "tone": "success",
                "left": left,
                "subtitle": left.as_ref().map(|l| t(Message::new(
                    "gui-nodes-file-left",
                    "The enrolment file is still at { $path }: it is of no more use",
                ).with("path", l.clone()))),
            })
        }
        Added::Refused { name, reason } => json!({
            "state": "refused",
            "text": t(Message::new("gui-nodes-add-refused", "{ $node } was not added: { $reason }")
                .with("node", name.clone())
                .with("reason", Explained::of_text(reason).reason)),
            "subtitle": hint(t, reason),
            "tone": "danger",
            "left": Value::Null,
        }),
    };
    json!([row])
}

/// What to do about a failed add's `reason`, in the interface's language,
/// when the error vocabulary knows its cause (its technical chain stays
/// in the log and the add's job).
fn hint(t: &dyn Fn(Message) -> String, reason: &str) -> Value {
    Explained::of_text(reason)
        .hint
        .map_or(Value::Null, |h| json!(t(h)))
}

/// The enrolment file named in `args` (`enrol`).
fn enrol_path(args: &Value) -> Result<PathBuf, String> {
    args["enrol"]
        .as_str()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| "`enrol`: the enrolment file's path".to_string())
}

/// Registers the Nodes commands over `link` through `register`.
pub fn register_commands(
    register: &mut Register<'_>,
    link: &Arc<dyn StorageLink>,
    texts: &egui_pop::i18n::I18n,
) {
    let (l, i18n) = (link.clone(), texts.clone());
    let nodes: Handler = Box::new(move |_, _| {
        let t = |m: Message| helios_i18n::message(&i18n, &m);
        let rows = node_rows(&t, &l.nodes()?, l.added().as_ref());
        let online = rows.iter().filter(|r| r["online"] == true).count();
        Ok(json!({
            "nodes": rows,
            "online": online,
            "added": added_rows(&t, l.added().as_ref()),
        }))
    });
    let i18n = texts.clone();
    let enrol_file: Handler = Box::new(move |args, _| {
        let t = |m: Message| helios_i18n::message(&i18n, &m);
        let path = enrol_path(args)?;
        let e = read_enrolment(&path).map_err(&t)?;
        let expires = day_of(e.expires_at / 1000);
        Ok(json!({
            "file": [{
                "path": path.display().to_string(),
                "name": e.name,
                "addresses": e.addresses.join(", "),
                "fingerprint": e.short_fingerprint(),
                "expires": expires,
                "detail": t(Message::new(
                    "gui-nodes-file-detail",
                    "{ $addresses } · certificate { $fingerprint } · valid until { $day }",
                )
                .with("addresses", e.addresses.join(", "))
                .with("fingerprint", e.short_fingerprint())
                .with("day", expires)),
            }],
        }))
    });
    let (l, i18n) = (link.clone(), texts.clone());
    let add: Handler = Box::new(move |args, _| {
        let t = |m: Message| helios_i18n::message(&i18n, &m);
        let path = enrol_path(args)?;
        let e = read_enrolment(&path).map_err(t)?;
        l.add_node(&path, &e.name)?;
        Ok(json!({ "adding": e.name }))
    });
    let l = link.clone();
    let resume: Handler = Box::new(move |args, _| {
        let id = args["id"]
            .as_str()
            .filter(|v| !v.is_empty())
            .ok_or("`id`: the node to finish adding")?;
        l.resume_add(id)?;
        Ok(json!({ "resuming": id }))
    });
    let l = link.clone();
    let delete: Handler = Box::new(move |args, _| {
        let path = args["path"].as_str().ok_or("`path`: the file to delete")?;
        let left = match l.added() {
            Some(Added::Done { answer }) => answer["file"]["left"].as_str().map(String::from),
            _ => None,
        };
        if left.as_deref() != Some(path) {
            return Err(format!(
                "{path} is not the enrolment file the last add left"
            ));
        }
        std::fs::remove_file(path).map_err(|e| format!("{path}: {e}"))?;
        l.forget_left();
        Ok(json!({ "deleted": path }))
    });
    let (l, i18n) = (link.clone(), texts.clone());
    let members: Handler = Box::new(move |_, _| {
        let t = |m: Message| helios_i18n::message(&i18n, &m);
        let rows: Vec<Value> = l.members()?.iter().map(|m| member_row(&t, m)).collect();
        Ok(json!({ "members": rows }))
    });
    let l = link.clone();
    let remove: Handler = Box::new(move |args, _| {
        let vault_id = args["vault_id"]
            .as_str()
            .filter(|v| !v.is_empty())
            .ok_or("`vault_id`: the member to remove")?;
        let member = l
            .members()?
            .into_iter()
            .find(|m| m["vault_id"] == vault_id)
            .ok_or_else(|| format!("node {vault_id} is no member of this library"))?;
        if member["self"] == true {
            return Err("a node does not remove itself from its library".into());
        }
        l.remove_member(vault_id)?;
        Ok(json!({ "removing": vault_id }))
    });
    for r in [
        register(
            CommandSpec::new(
                MEMBERS,
                "List the library's members from its admission roll: name, state (a member, this computer, removed), who admitted each and when",
                "Library",
            )
            .read_only(),
            members,
        ),
        register(
            CommandSpec::new(
                REMOVE_MEMBER,
                "Remove a member from the library (`vault_id`): a signed removal record every member receives; final",
                "Library",
            ),
            remove,
        ),
        register(
            CommandSpec::new(
                NODES,
                "List the nodes the library knows: name, state (online, or offline since a day), listen role; and how the last add ended",
                "Library",
            )
            .read_only(),
            nodes,
        ),
        register(
            CommandSpec::new(
                ENROL_FILE,
                "Read an enrolment file (`enrol`: its path): the node's name, addresses, a short certificate fingerprint and its expiry; never its token",
                "Library",
            )
            .read_only(),
            enrol_file,
        ),
        register(
            CommandSpec::new(
                ADD_ENROLLED,
                "Add the node an enrolment file names (`enrol`: its path), off the interface's thread, as a job with its steps; storage.nodes shows it at once in its step and says how it ended",
                "Library",
            ),
            add,
        ),
        register(
            CommandSpec::new(
                RESUME_ADD,
                "Finish adding a node (`id`) that enrolled and stopped at a later step (joining the library, the first exchange, the link): no new enrolment file; storage.nodes says how it ended",
                "Library",
            ),
            resume,
        ),
        register(
            CommandSpec::new(
                DELETE_FILE,
                "Delete the enrolment file the last add left outside the temp folder (`path`)",
                "Library",
            ),
            delete,
        ),
    ] {
        if let Err(e) = r {
            log::warn!("the Nodes page's commands: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn english(m: Message) -> String {
        helios_i18n::message(&helios_i18n::I18n::new("en"), &m)
    }

    fn write(dir: &Path, name: &str, doc: &Value) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, doc.to_string()).unwrap();
        path
    }

    fn file(expires_at: u64, version: u64) -> Value {
        json!({
            "format": FILE_FORMAT,
            "version": version,
            "name": "NAS",
            "vault_id": "v-nas",
            "addresses": ["tls://nas.local:7443"],
            "fingerprint": "ab".repeat(32),
            "token": "secret-token-never-shown",
            "expires_at": expires_at,
            "uses": 1,
        })
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("helios-nodes-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_file_reads_as_its_node_never_its_token() {
        let d = dir("read");
        let path = write(&d, "nas.enrol", &file(now_ms() + 3_600_000, 1));
        let e = read_enrolment(&path).unwrap();
        assert_eq!(e.name, "NAS");
        assert_eq!(e.addresses, ["tls://nas.local:7443"]);
        assert_eq!(e.short_fingerprint(), "abab abab abab abab");
        assert!(!format!("{e:?}").contains("secret-token"));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn each_bad_file_says_why() {
        let d = dir("bad");
        let expired = write(&d, "old.enrol", &file(1, 1));
        let newer = write(&d, "new.enrol", &file(now_ms() + 3_600_000, 2));
        let other = write(&d, "other.enrol", &json!({ "format": "x" }));
        let said = |p: &Path| english(read_enrolment(p).unwrap_err());
        assert!(said(&expired).contains("expired"), "{}", said(&expired));
        assert!(said(&newer).contains("version 2"), "{}", said(&newer));
        assert!(said(&other).contains("not an enrolment file"));
        assert!(said(&d.join("none.enrol")).contains("cannot be read"));
        let _ = std::fs::remove_dir_all(d);
    }

    /// The system's English an io failure is told in, by the error
    /// vocabulary's causes: none may reach a French row.
    const IO_ENGLISH: &[&str] = &[
        "No route to host",
        "Connection refused",
        "timed out",
        "Permission denied",
        "No space left on device",
        "Name or service not known",
        "os error",
    ];

    #[test]
    fn a_failed_add_is_told_in_french_without_the_systems_english() {
        let i18n = helios_i18n::I18n::new("fr");
        i18n.add_catalogues(helios_i18n::CATALOGUES).unwrap();
        let fr = |m: Message| helios_i18n::message(&i18n, &m);
        let reasons = [
            "cannot enrol with cloudy: connect 192.168.1.12:7443: No route to host (os error 113)",
            "nodes.add: Connection refused (os error 111)",
            "nodes.add: timed out after 10 s",
            "open /photos: Permission denied (os error 13)",
            "write: No space left on device (os error 28)",
            "failed to lookup address information: Name or service not known",
        ];
        for reason in reasons {
            let refused = Added::Refused {
                name: "cloudy".into(),
                reason: reason.into(),
            };
            let unfinished = Added::Unfinished {
                name: "cloudy".into(),
                id: "node-1".into(),
                step: AddStep::Linking,
                reason: reason.into(),
                answer: json!({}),
            };
            for added in [refused, unfinished] {
                let row = &added_rows(&fr, Some(&added))[0];
                let said = format!("{} {}", row["text"], row["subtitle"]);
                assert!(said.contains("cloudy"), "{said}");
                let hint = Explained::of_text(reason).hint.unwrap();
                assert_eq!(row["subtitle"], fr(hint.clone()), "the French hint");
                assert_ne!(row["subtitle"], hint.english.as_str(), "{said}");
                for english in IO_ENGLISH {
                    assert!(!said.contains(english), "{english} in {said}");
                }
            }
        }
        let row = &added_rows(
            &english,
            Some(&Added::Refused {
                name: "cloudy".into(),
                reason: "cannot enrol with cloudy: No route to host (os error 113)".into(),
            }),
        )[0];
        assert_eq!(
            row["text"],
            "cloudy was not added: The network found no route to the other computer."
        );
        assert_eq!(
            row["subtitle"],
            "Check that the other computer is on and on the same network."
        );
    }

    #[test]
    fn a_node_row_says_its_state_and_role() {
        let on = node_row(
            &english,
            &json!({ "id": "node-1", "name": "NAS", "state": "online", "listen": true }),
        );
        assert_eq!(on["stateText"], "Online");
        assert_eq!(on["tone"], "success");
        assert_eq!(on["listenText"], "Listens");
        let off = node_row(
            &english,
            &json!({ "id": "node-2", "state": "offline", "last_seen": 86_400_000u64 }),
        );
        assert_eq!(off["name"], "node-2");
        assert!(
            off["stateText"]
                .as_str()
                .unwrap()
                .starts_with("Offline since 19"),
            "{off}"
        );
        assert_eq!(off["tone"], Value::Null);
        // The state as an icon cell, its tip the same words.
        assert_eq!(on["stateIcon"]["icon"], "phosphor:cloud-check");
        assert_eq!(on["stateIcon"]["tone"], "success");
        assert_eq!(on["stateIcon"]["tip"], "Online");
        assert_eq!(off["stateIcon"]["icon"], "phosphor:cloud-slash");
        assert_eq!(off["stateIcon"]["tone"], "muted");
        assert_eq!(off["stateIcon"]["tip"], off["stateText"]);
        let icon = |state: &str, seen: Value| {
            node_row(
                &english,
                &json!({ "id": "n", "state": state, "last_seen": seen }),
            )["stateIcon"]
                .clone()
        };
        let asleep = icon("asleep", json!(86_400_000u64));
        assert_eq!(
            (asleep["icon"].as_str(), asleep["tone"].as_str()),
            (Some("phosphor:moon"), Some("muted"))
        );
        let refused = icon("refused", Value::Null);
        assert_eq!(
            (refused["icon"].as_str(), refused["tone"].as_str()),
            (Some("phosphor:prohibit"), Some("danger"))
        );
        let never = icon("offline", Value::Null);
        assert_eq!(
            (never["icon"].as_str(), never["tone"].as_str()),
            (Some("phosphor:hourglass"), Some("muted"))
        );
        assert_eq!(never["tip"], "Not reached yet");
    }
}
