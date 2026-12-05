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
/// `listenText`; and what its status record says (`kindIcon`,
/// `versionIcon`, `healthIcon` as icon cells with their plain words as
/// tips, `space` the fullest safe folder's share used with `spaceText`,
/// `statusDetail` every line of it, `versionDiffers`), unknown for a
/// node that sends none; and for its detail sheet the same in plain
/// words, a key each (`kindText`, `versionText`, `systemText`,
/// `healthText`, `foldersText` one safe folder per line, `latencyText`,
/// `lastSeenText`).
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
    let now = now_ms();
    let what = status_cells(t, node, now);
    let last_seen = match node["last_seen"].as_u64() {
        Some(ms) => format!("{} ({})", day_of(ms / 1000), ago(t, ms, now)),
        None => t(Message::new("gui-nodes-never", "Not reached yet")),
    };
    json!({
        "kindIcon": what.kind,
        "versionIcon": what.version,
        "healthIcon": what.health,
        "space": what.space,
        "spaceText": what.space_text,
        "statusDetail": what.detail,
        "versionDiffers": what.version_differs,
        "compat": compat_of(t, node).map(|c| c.state),
        "kindText": what.kind_text,
        "versionText": what.version_text,
        "systemText": what.system_text,
        "healthText": what.health_text,
        "foldersText": what.folders_text,
        "latencyText": what.latency_text,
        "lastSeenText": last_seen,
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

/// What a node's status record (`helios_node_core::status`, as
/// `nodes.list` gives it) shows in its row: icon cells for its kind, its
/// Helios version (warned when it differs from this computer's) and its
/// health; a space share (the fullest safe folder) with its words; and
/// the whole record in plain words, one line each.
struct StatusCells {
    kind: Value,
    version: Value,
    health: Value,
    space: Value,
    space_text: String,
    detail: String,
    version_differs: bool,
    /// The same in plain words, one per detail sheet line (empty: the
    /// record does not say).
    kind_text: String,
    version_text: String,
    system_text: String,
    health_text: String,
    folders_text: String,
    latency_text: String,
}

/// The version this computer runs.
const OWN_VERSION: &str = env!("CARGO_PKG_VERSION");

/// How a known node compares with this one, as its record keeps it
/// (`compat`, `helios_node_core::compat`): its state, a symbol and the
/// plain reason, the symbol's tip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompatCell {
    /// `behind`, `ahead` or `incompatible`.
    pub state: String,
    pub icon: &'static str,
    pub tone: Tone,
    /// "cloudy runs 0.99.2, this Helios runs 0.99.3"; "Incompatible:
    /// helios.photo.x v2 here, v1 there".
    pub text: String,
}

impl CompatCell {
    /// Whether the two nodes do not cross some points.
    pub fn incompatible(&self) -> bool {
        self.state == "incompatible"
    }
}

/// A known node's name: its name, else its id.
pub fn node_name(node: &Value) -> &str {
    node["name"]
        .as_str()
        .filter(|n| !n.is_empty())
        .or_else(|| node["id"].as_str())
        .unwrap_or_default()
}

/// How the known node `node` compares with this one: out of date (another
/// Helios release) or incompatible (a bus point at another major, not
/// crossed); None when the record says nothing.
pub fn compat_of(t: &dyn Fn(Message) -> String, node: &Value) -> Option<CompatCell> {
    let compat = &node["compat"];
    let state = compat["state"].as_str()?;
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    match state {
        // The other node is older: it is out of date.
        "behind" => Some(CompatCell {
            state: state.to_string(),
            icon: "phosphor:arrow-circle-up",
            tone: Tone::Warning,
            text: t(Message::new(
                "gui-nodes-compat-gap",
                "Out of date: { $node } runs { $version }, this Helios runs { $own }",
            )
            .with("node", node_name(node).to_string())
            .with("version", text(&compat["peer"]))
            .with("own", text(&compat["own"]))),
        }),
        // The other node is newer: this Helios is the one behind.
        "ahead" => Some(CompatCell {
            state: state.to_string(),
            icon: "phosphor:arrow-circle-up",
            tone: Tone::Warning,
            text: t(Message::new(
                "gui-nodes-compat-ahead",
                "This Helios ({ $own }) is older than { $node } ({ $version }): update this computer",
            )
            .with("node", node_name(node).to_string())
            .with("version", text(&compat["peer"]))
            .with("own", text(&compat["own"]))),
        }),
        "incompatible" => {
            let points: Vec<String> = compat["points"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|p| {
                    t(Message::new(
                        "gui-nodes-compat-point",
                        "{ $point } v{ $here } here, v{ $there } there",
                    )
                    .with("point", text(&p["point"]))
                    .with("here", text(&p["here"]))
                    .with("there", text(&p["there"])))
                })
                .collect();
            Some(CompatCell {
                state: state.to_string(),
                icon: "phosphor:plugs",
                tone: Tone::Danger,
                text: t(
                    Message::new("gui-nodes-compat-incompatible", "Incompatible: { $points }")
                        .with("points", points.join("; ")),
                ),
            })
        }
        _ => None,
    }
}

fn icon(name: &str, tone: Tone, tip: &str) -> Value {
    serde_json::to_value(IconCell::new(name).tone(tone).tip(CellText::plain(tip)))
        .unwrap_or_default()
}

/// How long ago `at` (milliseconds since the epoch) was, at `now`.
fn ago(t: &dyn Fn(Message) -> String, at: u64, now: u64) -> String {
    let minutes = now.saturating_sub(at) / 60_000;
    match minutes {
        0 => t(Message::new("gui-nodes-ago-now", "just now")),
        1..60 => t(Message::new("gui-nodes-ago-minutes", "{ $n } min ago").with("n", minutes)),
        60..1440 => t(Message::new("gui-nodes-ago-hours", "{ $n } h ago").with("n", minutes / 60)),
        _ => t(Message::new("gui-nodes-ago-days", "{ $n } d ago").with("n", minutes / 1440)),
    }
}

/// A safe folder's share used (0 to 1): its copies against its quota,
/// else the disk's used space against its size.
fn folder_share(folder: &Value) -> Option<f64> {
    let used = folder["used"].as_u64().unwrap_or(0);
    if let Some(quota) = folder["quota"].as_u64().filter(|q| *q > 0) {
        return Some((used as f64 / quota as f64).clamp(0.0, 1.0));
    }
    let capacity = folder["capacity"].as_u64().filter(|c| *c > 0)?;
    let free = folder["free"].as_u64()?.min(capacity);
    Some((capacity - free) as f64 / capacity as f64)
}

/// A safe folder in words: its name, what is free (under its quota, or
/// on its disk), and whether it is preferred or redundant.
fn folder_text(t: &dyn Fn(Message) -> String, folder: &Value) -> String {
    let name = folder["name"].as_str().unwrap_or_default().to_string();
    let used = folder["used"].as_u64().unwrap_or(0);
    let space = match (
        folder["quota"].as_u64(),
        folder["free"].as_u64(),
        folder["capacity"].as_u64(),
    ) {
        (Some(quota), _, _) => t(Message::new(
            "gui-nodes-folder-quota",
            "{ $used } used of a { $quota } quota",
        )
        .with("used", helios_storage::capacity_text(used))
        .with("quota", helios_storage::capacity_text(quota))),
        (None, Some(free), Some(capacity)) => t(Message::new(
            "gui-nodes-folder-free",
            "{ $free } free of { $capacity }",
        )
        .with("free", helios_storage::capacity_text(free.min(capacity)))
        .with("capacity", helios_storage::capacity_text(capacity))),
        _ => t(Message::new("gui-nodes-folder-unknown", "space unknown")),
    };
    let mut marks = Vec::new();
    if folder["preferred"] == true {
        marks.push(t(Message::new("gui-nodes-folder-preferred", "preferred")));
    }
    if folder["class"] == "protected" {
        marks.push(t(Message::new("gui-nodes-folder-redundant", "redundant")));
    }
    let marks = if marks.is_empty() {
        String::new()
    } else {
        format!(" ({})", marks.join(", "))
    };
    format!("{name}: {space}{marks}")
}

fn status_cells(t: &dyn Fn(Message) -> String, node: &Value, now: u64) -> StatusCells {
    let status = &node["status"];
    let unknown = t(Message::new(
        "gui-nodes-status-unknown",
        "Unknown: this node does not say (an older Helios, or not reached yet)",
    ));
    let mut detail = Vec::new();
    let mut kind_text = unknown.clone();
    let kind = match status["kind"].as_str() {
        Some("headless") => {
            let text = t(Message::new(
                "gui-nodes-kind-headless",
                "Headless node (a server, a NAS)",
            ));
            detail.push(text.clone());
            kind_text.clone_from(&text);
            icon("phosphor:hard-drives", Tone::Info, &text)
        }
        Some("desktop") => {
            let text = t(Message::new("gui-nodes-kind-desktop", "Desktop"));
            detail.push(text.clone());
            kind_text.clone_from(&text);
            icon("phosphor:desktop", Tone::Info, &text)
        }
        _ => icon("phosphor:question", Tone::Muted, &unknown),
    };
    // The version it runs: the record's, else the one its hello gave.
    let version = status["version"]
        .as_str()
        .or_else(|| node["version"].as_str())
        .filter(|v| !v.is_empty());
    let version_differs = version.is_some_and(|v| v != OWN_VERSION);
    let mut version_text = unknown.clone();
    let version = match version {
        Some(v) if version_differs => {
            let text = t(Message::new(
                "gui-nodes-version-differs",
                "Helios { $version }: this computer runs { $own }",
            )
            .with("version", v.to_string())
            .with("own", OWN_VERSION));
            detail.push(text.clone());
            version_text.clone_from(&text);
            icon("phosphor:seal-warning", Tone::Warning, &text)
        }
        Some(v) => {
            let text = t(Message::new(
                "gui-nodes-version-same",
                "Helios { $version }, as this computer",
            )
            .with("version", v.to_string()));
            detail.push(text.clone());
            version_text.clone_from(&text);
            icon("phosphor:seal-check", Tone::Success, &text)
        }
        None => icon("phosphor:question", Tone::Muted, &unknown),
    };
    // Out of date or incompatible (`helios_node_core::compat`): its own
    // symbol over the version's, the reason in its tip.
    let version = match compat_of(t, node) {
        Some(c) => {
            detail.push(c.text.clone());
            version_text.clone_from(&c.text);
            icon(c.icon, c.tone, &c.text)
        }
        None => version,
    };
    let mut system_text = String::new();
    if let Some(os) = status["os"]["name"].as_str() {
        let system = status["os"]["version"].as_str().unwrap_or(os);
        let arch = status["os"]["arch"].as_str().unwrap_or_default();
        // The sheet's line is labelled already: there, no "System:".
        system_text = format!("{system} ({arch})");
        detail.push(t(Message::new(
            "gui-nodes-system",
            "System: { $system } ({ $arch })",
        )
        .with("system", system.to_string())
        .with("arch", arch.to_string())));
    }
    if let Some(up) = status["uptime_s"].as_u64() {
        detail.push(t(Message::new(
            "gui-nodes-uptime",
            "Running for { $hours } h",
        )
        .with("hours", up / 3600)));
    }
    let health_of = &status["health"];
    let checked = health_of["last_run"]
        .as_u64()
        .map(|at| {
            t(Message::new("gui-nodes-health-checked", "checked { $ago }")
                .with("ago", ago(t, at, now)))
        })
        .unwrap_or_default();
    let attention = health_of["attention"].as_u64().unwrap_or(0);
    // The health in words (`health_text`, the sheet's line, labelled
    // already), and as the icon's tip and the record's line, "Health: …".
    let (name, tone, health_text) = match (health_of["ran"].as_bool(), health_of["level"].as_str())
    {
        (Some(true), Some("problem")) => (
            "phosphor:warning-octagon",
            Tone::Danger,
            t(Message::new(
                "gui-nodes-health-problem",
                "{ $n } to look at, a problem among them; { $checked }",
            )
            .with("n", attention)
            .with("checked", checked)),
        ),
        (Some(true), Some("warning")) => (
            "phosphor:warning",
            Tone::Warning,
            t(
                Message::new("gui-nodes-health-warning", "{ $n } warnings; { $checked }")
                    .with("n", attention)
                    .with("checked", checked),
            ),
        ),
        (Some(true), _) => (
            "phosphor:heartbeat",
            Tone::Success,
            t(
                Message::new("gui-nodes-health-ok", "all good; { $checked }")
                    .with("checked", checked),
            ),
        ),
        (Some(false), _) => (
            "phosphor:hourglass",
            Tone::Muted,
            t(Message::new("gui-nodes-health-pending", "not checked yet")),
        ),
        (None, _) => ("phosphor:question", Tone::Muted, unknown.clone()),
    };
    let text = if health_of["ran"].is_boolean() {
        t(Message::new("gui-nodes-health-line", "Health: { $health }")
            .with("health", health_text.clone()))
    } else {
        health_text.clone()
    };
    if health_of.is_object() {
        detail.push(text.clone());
    }
    let jobs = status["jobs"]["running"].as_u64().unwrap_or(0);
    if jobs > 0 {
        detail.push(t(Message::new(
            "gui-nodes-jobs",
            "{ $n } jobs running (scans, backups, imports)",
        )
        .with("n", jobs)));
    }
    let health = icon(name, tone, &text);
    let folders: Vec<&Value> = status["folders"]
        .as_array()
        .map(|f| f.iter().collect())
        .unwrap_or_default();
    let fullest = folders
        .iter()
        .filter_map(|f| folder_share(f).map(|s| (s, *f)))
        .max_by(|a, b| a.0.total_cmp(&b.0));
    let texts: Vec<String> = folders.iter().map(|f| folder_text(t, f)).collect();
    detail.extend(texts.iter().cloned());
    let folders_text = texts.join("\n");
    let (space, space_text) = match fullest {
        Some((share, folder)) => (json!(share), folder_text(t, folder)),
        None if status.is_object() => (
            Value::Null,
            t(Message::new("gui-nodes-no-folders", "No safe folder")),
        ),
        None => (Value::Null, String::new()),
    };
    let mut latency_text = String::new();
    if let Some(ms) = node["latency_ms"].as_u64() {
        latency_text = t(Message::new("gui-nodes-latency", "Answers in { $ms } ms").with("ms", ms));
        detail.push(latency_text.clone());
    }
    StatusCells {
        kind,
        version,
        health,
        space,
        space_text,
        detail: detail.join("\n"),
        version_differs,
        kind_text,
        version_text,
        system_text,
        health_text,
        folders_text,
        latency_text,
    }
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

/// The id of the Decisions panel's question about the known node `id`
/// found incompatible ([`CompatAsks`]).
pub fn compat_ask_id(id: &str) -> String {
    format!("node-compat:{id}")
}

/// The Decisions panel's questions about the known nodes found
/// incompatible (`helios_node_core::compat`): one per node, "Update
/// cloudy", its reason the points not crossed. No popup: a question
/// waits in the panel ([`Kind::Ask`](egui_pop::model::notice::Kind)).
/// Raised once, again only when its reason changes; resolved once the
/// node is compatible again or forgotten.
#[derive(Debug, Default)]
pub struct CompatAsks {
    /// The questions raised, by node id: their reason.
    raised: std::collections::BTreeMap<String, String>,
}

/// What [`CompatAsks::update`] found: the questions to raise (new, or
/// their reason changed), and the ids of those to resolve.
#[derive(Debug, Default)]
pub struct AskChanges {
    pub raise: Vec<egui_pop::model::notice::Notice>,
    pub resolve: Vec<String>,
}

impl CompatAsks {
    /// The changes since the last update, the known nodes now `nodes`
    /// (as `nodes.list` answers them).
    pub fn update(&mut self, t: &dyn Fn(Message) -> String, nodes: &[Value]) -> AskChanges {
        use egui_pop::model::notice::{Notice, Origin};
        let mut changes = AskChanges::default();
        let mut now = std::collections::BTreeMap::new();
        for node in nodes {
            let Some(id) = node["id"].as_str() else {
                continue;
            };
            let Some(cell) = compat_of(t, node).filter(CompatCell::incompatible) else {
                continue;
            };
            now.insert(id.to_string(), cell.text.clone());
            if self.raised.get(id) == Some(&cell.text) {
                continue;
            }
            let name = node_name(node).to_string();
            let headline = t(Message::new("gui-nodes-compat-update", "Update { $node }")
                .with("node", name.clone()));
            let hint = t(Message::new(
                "gui-nodes-compat-update-hint",
                "Install on { $node } the Helios release this computer runs ({ $own }): the points listed do not cross until then",
            )
            .with("node", name.clone())
            .with("own", OWN_VERSION));
            changes.raise.push(
                Notice::warning(headline)
                    .id(compat_ask_id(id))
                    .ask()
                    .origin(Origin::Background)
                    .reason(cell.text)
                    .hint(hint)
                    .subject(format!("node:{id}"))
                    .place("settings/storage/nodes"),
            );
        }
        changes.resolve = self
            .raised
            .keys()
            .filter(|id| !now.contains_key(*id))
            .map(|id| compat_ask_id(id))
            .collect();
        self.raised = now;
        changes
    }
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
    fn a_node_row_flags_a_version_other_than_this_computers() {
        let row = |version: &str| {
            node_row(
                &english,
                &json!({ "id": "n", "state": "online",
                         "status": { "kind": "desktop", "version": version } }),
            )
        };
        let same = row(OWN_VERSION);
        assert_eq!(same["versionDiffers"], false);
        assert_eq!(same["versionIcon"]["icon"], "phosphor:seal-check");
        assert_eq!(same["kindIcon"]["icon"], "phosphor:desktop");
        let other = row("0.1.0-old");
        assert_eq!(other["versionDiffers"], true);
        assert_eq!(other["versionIcon"]["icon"], "phosphor:seal-warning");
        assert_eq!(other["versionIcon"]["tone"], "warning");
        assert!(
            other["versionIcon"]["tip"]
                .as_str()
                .unwrap()
                .contains(OWN_VERSION),
            "{other}"
        );
        // A node that sends no record: unknown, no space shown.
        let old = node_row(&english, &json!({ "id": "n", "state": "online" }));
        assert_eq!(old["kindIcon"]["icon"], "phosphor:question");
        assert_eq!(old["healthIcon"]["icon"], "phosphor:question");
        assert_eq!(old["space"], Value::Null);
    }

    #[test]
    fn a_node_row_shows_out_of_date_or_incompatible_as_a_symbol_with_its_reason() {
        let node = |compat: Value| {
            json!({ "id": "node-1", "name": "cloudy", "state": "online",
                    "status": { "version": OWN_VERSION }, "compat": compat })
        };
        // The same point versions: no state, the version's own symbol.
        let same = node_row(&english, &node(Value::Null));
        assert_eq!(same["compat"], Value::Null);
        assert_eq!(same["versionIcon"]["icon"], "phosphor:seal-check");
        // A release apart: out of date, the versions in its tip.
        let gap = node_row(
            &english,
            &node(json!({ "state": "behind", "own": "0.99.3", "peer": "0.99.2", "points": [] })),
        );
        assert_eq!(gap["compat"], "behind");
        assert_eq!(gap["versionIcon"]["icon"], "phosphor:arrow-circle-up");
        assert_eq!(gap["versionIcon"]["tone"], "warning");
        assert_eq!(
            gap["versionIcon"]["tip"],
            "Out of date: cloudy runs 0.99.2, this Helios runs 0.99.3"
        );
        // The other node newer: this Helios is the one behind.
        let ahead = node_row(
            &english,
            &node(json!({ "state": "ahead", "own": "0.99.3", "peer": "0.100.0", "points": [] })),
        );
        assert_eq!(ahead["compat"], "ahead");
        assert_eq!(ahead["versionIcon"]["icon"], "phosphor:arrow-circle-up");
        assert_eq!(
            ahead["versionIcon"]["tip"],
            "This Helios (0.99.3) is older than cloudy (0.100.0): update this computer"
        );
        // A point at another major: incompatible, the point in its tip.
        let clash = node(
            json!({ "state": "incompatible", "own": "0.99.3", "peer": "0.99.3",
            "points": [{ "point": "helios.photo.x", "here": "2", "there": "1" }] }),
        );
        let row = node_row(&english, &clash);
        assert_eq!(row["compat"], "incompatible");
        assert_eq!(row["versionIcon"]["icon"], "phosphor:plugs");
        assert_eq!(row["versionIcon"]["tone"], "danger");
        assert_eq!(
            row["versionIcon"]["tip"],
            "Incompatible: helios.photo.x v2 here, v1 there"
        );
        assert_eq!(row["versionText"], row["versionIcon"]["tip"]);

        // In the Decisions panel: one question for the incompatible node
        // only, raised once, resolved once it is compatible again.
        let mut asks = CompatAsks::default();
        let gap_node = node(json!({ "state": "ahead", "own": "0.99.3", "peer": "0.100.0" }));
        let first = asks.update(&english, &[clash.clone(), gap_node.clone()]);
        assert_eq!(first.raise.len(), 1);
        let ask = &first.raise[0];
        assert_eq!(ask.id.as_str(), "node-compat:node-1");
        assert_eq!(ask.kind, egui_pop::model::notice::Kind::Ask);
        assert_eq!(ask.headline, "Update cloudy");
        assert_eq!(
            ask.reason.as_deref(),
            Some("Incompatible: helios.photo.x v2 here, v1 there")
        );
        assert!(ask.hint.as_deref().unwrap().contains(OWN_VERSION));
        let again = asks.update(&english, &[clash]);
        assert!(again.raise.is_empty() && again.resolve.is_empty());
        let fixed = asks.update(&english, &[node(Value::Null)]);
        assert!(fixed.raise.is_empty());
        assert_eq!(fixed.resolve, ["node-compat:node-1"]);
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
