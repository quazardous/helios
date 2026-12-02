//! `helios report`: read-only reports to check a library from a shell.
//!
//! A report reads what it needs from the node holding the library through
//! its read commands (the same the desktop and agents read), then says it
//! as aligned tables in the user's language ([`crate::words`]), or as JSON
//! for scripts. Each report says whether it found a problem: the command
//! exits with 1 when one did.
//!
//! The reports are a registry ([`REPORTS`]): each names the read commands
//! it needs and builds its answer from them, so a new report is one entry
//! and one function.

use std::collections::BTreeMap;

use helios_core::Message;
use serde_json::{Value, json};

use crate::words::Words;

/// What a report reads: each command's answer, or why it has none.
pub type Facts = BTreeMap<&'static str, Result<Value, String>>;

/// The read commands the reports use.
pub const FACETS: &str = "library.facets";
pub const FOLDERS: &str = "library.folders";
pub const ANOMALIES: &str = helios_node_core::folder_anomalies::ANOMALIES;
pub const SCAN: &str = crate::folder_scan::STATUS;
pub const VOLUMES: &str = helios_node_core::library::STORAGE_VOLUMES;
pub const NODES: &str = helios_node_core::nodes::LIST;
pub const DUPLICATES: &str = helios_node_core::library_copies::DUPLICATES;
pub const OFFLINE: &str = helios_node_core::library_copies::OFFLINE;
pub const COVERAGE: &str = helios_node_core::backup_coverage::COVERAGE;
pub const CONFLICTS: &str = helios_node_core::conflicts::LIST;

pub use helios_node_core::library_copies::Scope;

/// What the command line asks beside the reports' names: which
/// duplicates (`--local`, `--cross`) and how many rows (`--limit`).
#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub scope: Scope,
    pub limit: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            scope: Scope::All,
            limit: 50,
        }
    }
}

/// The params each read command is asked with.
pub fn params_of(command: &str, options: &Options) -> Value {
    match command {
        FACETS | FOLDERS => json!({ "query": {} }),
        DUPLICATES => json!({ "scope": options.scope.as_str(), "limit": options.limit }),
        OFFLINE | COVERAGE => json!({ "limit": options.limit }),
        _ => json!({}),
    }
}

/// One report: its name, its line for `--list`, what it reads and how it
/// is built.
pub struct Spec {
    pub name: &'static str,
    pub line: fn() -> Message,
    pub needs: &'static [&'static str],
    pub build: fn(&Facts, &Words, usize) -> Built,
}

/// The reports, in the order `--list` names them.
pub const REPORTS: &[Spec] = &[
    Spec {
        name: "summary",
        line: || {
            Message::new(
                "report-line-summary",
                "photos per node, volume and file type; present or offline; the last scan; the culling state",
            )
        },
        needs: &[FACETS, FOLDERS, VOLUMES, SCAN, NODES],
        build: summary,
    },
    Spec {
        name: "scan",
        line: || {
            Message::new(
                "report-line-scan",
                "the folder scan's state and counters, and the files that failed with their reasons",
            )
        },
        needs: &[SCAN],
        build: scan,
    },
    Spec {
        name: "folders",
        line: || {
            Message::new(
                "report-line-folders",
                "the folder tree per node and volume with counts, and its anomalies",
            )
        },
        needs: &[FOLDERS, ANOMALIES, VOLUMES, SCAN, NODES],
        build: folders,
    },
    Spec {
        name: "duplicates",
        line: || {
            Message::new(
                "report-line-duplicates",
                "the exact duplicates within this node (--local) and across nodes (--cross), the bytes to reclaim, the renamed pairs",
            )
        },
        needs: &[DUPLICATES, VOLUMES, NODES],
        build: duplicates,
    },
    Spec {
        name: "offline",
        line: || {
            Message::new(
                "report-line-offline",
                "the photos this node cannot read, grouped by why: volume unplugged, node offline, file missing, remote only",
            )
        },
        needs: &[OFFLINE, VOLUMES, NODES],
        build: offline,
    },
    Spec {
        name: "backup",
        line: || {
            Message::new(
                "report-line-backup",
                "the backup strategy in force, the photos short of its copies by node and volume, the copies on each disk and when it was last seen, the cards safe to format",
            )
        },
        needs: &[COVERAGE, NODES],
        build: backup,
    },
    Spec {
        name: "conflicts",
        line: || {
            Message::new(
                "report-line-conflicts",
                "the replication conflicts waiting: both values with their node and time, and the one kept by default",
            )
        },
        needs: &[CONFLICTS],
        build: conflicts,
    },
    Spec {
        name: "unreadable",
        line: || {
            Message::new(
                "report-line-unreadable",
                "the files that could not be read or decoded: path, node, error and when",
            )
        },
        needs: &[SCAN],
        build: unreadable,
    },
];

/// A report built: its JSON, its text lines, whether it found a problem.
#[derive(Debug)]
pub struct Built {
    pub json: Value,
    pub text: Vec<String>,
    pub problem: bool,
}

/// The reports `names` asks for (`summary,scan`), in its order, each once;
/// an unknown name is refused with the known ones.
pub fn parse(names: &str) -> Result<Vec<&'static Spec>, Message> {
    let mut out: Vec<&'static Spec> = Vec::new();
    for name in names.split(',').map(str::trim).filter(|n| !n.is_empty()) {
        let Some(spec) = REPORTS.iter().find(|s| s.name == name) else {
            return Err(Message::new(
                "report-unknown",
                "unknown report `{ $name }`: the reports are { $known }",
            )
            .with("name", name)
            .with("known", known()));
        };
        if !out.iter().any(|s| s.name == name) {
            out.push(spec);
        }
    }
    if out.is_empty() {
        return Err(Message::new("report-none", "name a report: { $known }").with("known", known()));
    }
    Ok(out)
}

fn known() -> String {
    REPORTS
        .iter()
        .map(|s| s.name)
        .collect::<Vec<_>>()
        .join(", ")
}

/// `--list`: each report's name and line.
pub fn list(words: &Words) -> Vec<String> {
    let rows: Vec<Vec<String>> = REPORTS
        .iter()
        .map(|s| vec![s.name.to_string(), words.text(&(s.line)())])
        .collect();
    table(&rows, &[])
}

/// The read commands `reports` need, each once.
pub fn needs(reports: &[&Spec]) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for need in reports.iter().flat_map(|s| s.needs.iter()) {
        if !out.contains(need) {
            out.push(need);
        }
    }
    out
}

/// Every report of `reports` built from `facts`: the JSON document
/// (`{"reports": {NAME: …}, "problem": bool}`), the text, and whether one
/// found a problem.
pub fn run(reports: &[&Spec], facts: &Facts, words: &Words, limit: usize) -> Built {
    let mut json = serde_json::Map::new();
    let mut text = Vec::new();
    let mut problem = false;
    for spec in reports {
        let mut built = (spec.build)(facts, words, limit);
        built.json["problem"] = json!(built.problem);
        problem |= built.problem;
        json.insert(spec.name.into(), built.json);
        if !text.is_empty() {
            text.push(String::new());
        }
        text.push(format!("== {} ==", spec.name));
        text.extend(built.text);
    }
    Built {
        json: json!({ "reports": json, "problem": problem }),
        text,
        problem,
    }
}

/// A path shortened in its middle to at most `max` characters.
pub fn shorten(path: &str, max: usize) -> String {
    let chars: Vec<char> = path.chars().collect();
    if chars.len() <= max || max < 5 {
        return path.to_string();
    }
    let keep = max - 1;
    let head = keep / 3;
    let tail = keep - head;
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(&chars[chars.len() - tail..]);
    out
}

/// Rows aligned in columns; the columns `right` names are aligned right
/// (numbers). The last column is not padded.
pub fn table(rows: &[Vec<String>], right: &[usize]) -> Vec<String> {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let width = |c: usize| {
        rows.iter()
            .filter_map(|r| r.get(c))
            .map(|s| s.chars().count())
            .max()
            .unwrap_or(0)
    };
    let widths: Vec<usize> = (0..columns).map(width).collect();
    rows.iter()
        .map(|row| {
            let cells: Vec<String> = row
                .iter()
                .enumerate()
                .map(|(c, cell)| {
                    let pad = widths[c].saturating_sub(cell.chars().count());
                    if right.contains(&c) {
                        format!("{}{cell}", " ".repeat(pad))
                    } else if c + 1 == row.len() {
                        cell.clone()
                    } else {
                        format!("{cell}{}", " ".repeat(pad))
                    }
                })
                .collect();
            format!("  {}", cells.join("  ")).trim_end().to_string()
        })
        .collect()
}

/// How long paths may be in a table.
const PATH_WIDTH: usize = 60;

fn answer<'a>(facts: &'a Facts, command: &str) -> Option<&'a Value> {
    facts.get(command).and_then(|r| r.as_ref().ok())
}

fn count(v: &Value) -> u64 {
    v.as_u64().unwrap_or(0)
}

/// A facet's counts, by value.
fn facet(facts: &Facts, name: &str) -> BTreeMap<String, u64> {
    answer(facts, FACETS)
        .and_then(|a| a["facets"][name].as_object())
        .map(|m| m.iter().map(|(k, v)| (k.clone(), count(v))).collect())
        .unwrap_or_default()
}

/// The place a remote location's path names: `helios-node:<vault id>/…`.
fn remote_vault(path: &str) -> Option<&str> {
    let rest = path.strip_prefix(helios_vault::REMOTE)?;
    Some(rest.split('/').next().unwrap_or(rest))
}

/// Known nodes by vault id: their name and state.
fn nodes_by_vault(facts: &Facts) -> BTreeMap<String, (String, String)> {
    answer(facts, NODES)
        .and_then(|a| a["nodes"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|n| {
            Some((
                n["vault_id"].as_str()?.to_string(),
                (
                    n["name"].as_str().unwrap_or("?").to_string(),
                    n["state"].as_str().unwrap_or("?").to_string(),
                ),
            ))
        })
        .collect()
}

/// Volumes by id: their name and the node they were last seen on.
fn volumes(facts: &Facts) -> BTreeMap<String, (String, String)> {
    answer(facts, VOLUMES)
        .and_then(|a| a["volumes"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|v| {
            let node = v["node"]
                .as_str()
                .or_else(|| v["last_seen"]["node"].as_str())
                .unwrap_or("?");
            Some((
                v["id"].as_str()?.to_string(),
                (
                    v["name"].as_str().unwrap_or("?").to_string(),
                    node.to_string(),
                ),
            ))
        })
        .collect()
}

/// Whether a folder scan runs now.
fn scanning(facts: &Facts) -> bool {
    answer(facts, SCAN).is_some_and(|s| s["running"] == true)
}

/// The groups of `library.folders`: each volume (`None`: no volume) with
/// its folders and counts.
fn folder_groups(facts: &Facts) -> Vec<(Option<String>, BTreeMap<String, u64>)> {
    answer(facts, FOLDERS)
        .and_then(|a| a["folders"].as_array())
        .into_iter()
        .flatten()
        .map(|g| {
            let folders = g["folders"]
                .as_object()
                .map(|m| m.iter().map(|(k, v)| (k.clone(), count(v))).collect())
                .unwrap_or_default();
            (g["volume"].as_str().map(str::to_string), folders)
        })
        .collect()
}

/// A place the folders are counted in: a volume, the local copies on no
/// volume, or another node's places.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    Volume(String),
    NoVolume,
    Remote(String),
}

/// The folder groups split by [`Place`], another node's folders apart.
fn places(facts: &Facts) -> BTreeMap<Place, BTreeMap<String, u64>> {
    let mut out: BTreeMap<Place, BTreeMap<String, u64>> = BTreeMap::new();
    for (volume, folders) in folder_groups(facts) {
        for (path, n) in folders {
            let place = match (&volume, remote_vault(&path)) {
                (_, Some(vault)) => Place::Remote(vault.to_string()),
                (Some(v), None) => Place::Volume(v.clone()),
                (None, None) => Place::NoVolume,
            };
            out.entry(place).or_default().insert(path, n);
        }
    }
    out
}

/// A place's name and its node, in words.
fn place_words(place: &Place, facts: &Facts, words: &Words) -> (String, String) {
    match place {
        Place::Volume(id) => volumes(facts)
            .get(id)
            .cloned()
            .unwrap_or_else(|| (id.clone(), "?".into())),
        Place::NoVolume => (
            words.text(&Message::new("report-no-volume", "no volume")),
            words.text(&Message::new("report-this-node", "this node")),
        ),
        Place::Remote(vault) => (
            words.text(&Message::new("report-remote-places", "its places")),
            nodes_by_vault(facts)
                .get(vault)
                .map_or_else(|| vault.clone(), |(name, _)| name.clone()),
        ),
    }
}

/// A place's photos: its largest folder count (its top folder holds
/// every photo below).
fn photos_of(folders: &BTreeMap<String, u64>) -> u64 {
    folders.values().copied().max().unwrap_or(0)
}

/// What a read command failed with, said once in a report.
fn unread(facts: &Facts, command: &str, words: &Words) -> Option<String> {
    match facts.get(command) {
        Some(Err(e)) => Some(
            words.text(
                &Message::new("report-unread", "not read: { $command }: { $error }")
                    .with("command", command)
                    .with("error", e.as_str()),
            ),
        ),
        _ => None,
    }
}

fn summary(facts: &Facts, words: &Words, limit: usize) -> Built {
    let mut text = Vec::new();
    let mut problems: Vec<String> = Vec::new();
    for command in [FACETS, FOLDERS] {
        if let Some(e) = unread(facts, command, words) {
            text.push(e);
            problems.push(format!("{command} not read"));
        }
    }
    let presence = facet(facts, "presence");
    let total: u64 = presence.values().sum();
    let (present, offline, missing) = (
        presence.get("present").copied().unwrap_or(0),
        presence.get("offline").copied().unwrap_or(0),
        presence.get("missing").copied().unwrap_or(0),
    );
    text.push(words.text(
        &Message::new(
            "report-summary-photos",
            "{ $total } photos: { $present } present, { $offline } offline, { $missing } missing",
        )
        .with("total", total)
        .with("present", present)
        .with("offline", offline)
        .with("missing", missing),
    ));
    if missing > 0 {
        problems.push(format!("{missing} photos missing"));
    }

    // Per node and volume.
    let places = places(facts);
    let mut rows = vec![vec![
        words.text(&Message::new("report-col-node", "Node")),
        words.text(&Message::new("report-col-volume", "Volume")),
        words.text(&Message::new("report-col-photos", "Photos")),
    ]];
    let mut where_json = Vec::new();
    for (place, folders) in &places {
        let (name, node) = place_words(place, facts, words);
        let n = photos_of(folders);
        rows.push(vec![node.clone(), name.clone(), n.to_string()]);
        where_json.push(json!({
            "node": node_key(place, facts),
            "volume": match place { Place::Volume(id) => json!(id), _ => Value::Null },
            "remote": matches!(place, Place::Remote(_)),
            "photos": n,
        }));
    }
    text.push(String::new());
    text.extend(table(&rows, &[2]));

    // File types and culling.
    let file_types = facet(facts, "file_type");
    let cull = facet(facts, "cull");
    for (title, values) in [
        (
            Message::new("report-col-file-type", "File type"),
            &file_types,
        ),
        (Message::new("report-col-culling", "Culling"), &cull),
    ] {
        let mut rows = vec![vec![
            words.text(&title),
            words.text(&Message::new("report-col-photos", "Photos")),
        ]];
        let mut sorted: Vec<(&String, &u64)> = values.iter().collect();
        sorted.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        for (value, n) in sorted.into_iter().take(limit) {
            rows.push(vec![value.clone(), n.to_string()]);
        }
        text.push(String::new());
        text.extend(table(&rows, &[1]));
    }

    // The last scan.
    text.push(String::new());
    let scan_json = if let Some(s) = answer(facts, SCAN) {
        let last = &s["last"];
        let failed = count(&s["current"]["failed"]).max(count(&last["failed"]))
            + count(&s["current"]["unreadable"]).max(count(&last["unreadable"]));
        text.push(scan_line(s, words));
        if failed > 0 {
            problems.push(format!("{failed} files or folders failed in the scan"));
        }
        json!({ "running": s["running"], "last_ended": s["last_ended"],
                    "failed": failed })
    } else {
        text.push(words.text(&Message::new(
            "report-scan-none",
            "Scan: this node has no folder scan",
        )));
        Value::Null
    };

    // The other nodes.
    let nodes: Vec<Value> = answer(facts, NODES)
        .and_then(|a| a["nodes"].as_array())
        .cloned()
        .unwrap_or_default();
    if !nodes.is_empty() {
        let mut rows = vec![vec![
            words.text(&Message::new("report-col-known-node", "Known node")),
            words.text(&Message::new("report-col-state", "State")),
        ]];
        for n in nodes.iter().take(limit) {
            rows.push(vec![
                n["name"].as_str().unwrap_or("?").to_string(),
                n["state"].as_str().unwrap_or("?").to_string(),
            ]);
        }
        text.push(String::new());
        text.extend(table(&rows, &[]));
    }
    let nodes_json: Vec<Value> = nodes
        .iter()
        .map(|n| json!({ "name": n["name"], "state": n["state"], "vault_id": n["vault_id"] }))
        .collect();
    Built {
        json: json!({
            "photos": total,
            "presence": { "present": present, "offline": offline, "missing": missing },
            "places": where_json,
            "file_types": file_types,
            "cull": cull,
            "scan": scan_json,
            "nodes": nodes_json,
            "problems": problems,
        }),
        problem: !problems.is_empty(),
        text,
    }
}

/// A place's node, for JSON: a volume's node name, `null` for this
/// node, another node's vault id.
fn node_key(place: &Place, facts: &Facts) -> Value {
    match place {
        Place::Volume(id) => volumes(facts)
            .get(id)
            .map_or(Value::Null, |(_, node)| json!(node)),
        Place::NoVolume => Value::Null,
        Place::Remote(vault) => json!(vault),
    }
}

/// The scan in one line: running, or when it last ended.
fn scan_line(s: &Value, words: &Words) -> String {
    if s["running"] == true {
        words.text(
            &Message::new(
                "report-scan-running",
                "Scan: running, { $seen } files seen, { $hashed } read so far",
            )
            .with("seen", count(&s["current"]["seen"]))
            .with("hashed", count(&s["current"]["hashed"])),
        )
    } else if let Some(ended) = s["last_ended"].as_u64() {
        words.text(
            &Message::new(
                "report-scan-ended",
                "Scan: the last one ended { $when }, { $imported } imported, { $failed } failed",
            )
            .with("when", when(ended))
            .with("imported", count(&s["last"]["imported"]))
            .with("failed", count(&s["last"]["failed"])),
        )
    } else {
        words.text(&Message::new(
            "report-scan-never",
            "Scan: none since the node started",
        ))
    }
}

/// A time in seconds since the epoch, as UTC `YYYY-MM-DD HH:MM`.
pub fn when(secs: u64) -> String {
    let days = secs / 86_400;
    let rem = secs % 86_400;
    // Civil from days (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02} UTC",
        rem / 3600,
        rem % 3600 / 60
    )
}

/// The scan counters a report shows, in order, each with its meaning.
const COUNTERS: &[&str] = &[
    "folders",
    "unreadable",
    "seen",
    "known",
    "settling",
    "candidates",
    "hashed",
    "imported",
    "unchanged",
    "duplicates",
    "failed",
];

fn counter_words(name: &str) -> Message {
    match name {
        "folders" => Message::new("report-counter-folders", "declared folders walked"),
        "unreadable" => Message::new("report-counter-unreadable", "folders not listed"),
        "seen" => Message::new("report-counter-seen", "files listed (first pass)"),
        "known" => Message::new("report-counter-known", "known by their stat, not read"),
        "settling" => Message::new(
            "report-counter-settling",
            "still being written, left for later",
        ),
        "candidates" => Message::new("report-counter-candidates", "new or changed, to read"),
        "hashed" => Message::new("report-counter-hashed", "read and hashed (second pass)"),
        "imported" => Message::new(
            "report-counter-imported",
            "imported, or a new place of a photo",
        ),
        "unchanged" => Message::new(
            "report-counter-unchanged",
            "read, as the library holds them",
        ),
        "duplicates" => Message::new("report-counter-duplicates", "exact duplicates left out"),
        _ => Message::new("report-counter-failed", "files that failed"),
    }
}

fn scan(facts: &Facts, words: &Words, limit: usize) -> Built {
    let Some(s) = answer(facts, SCAN) else {
        let mut text = vec![words.text(&Message::new(
            "report-scan-none",
            "Scan: this node has no folder scan",
        ))];
        text.extend(unread(facts, SCAN, words));
        return Built {
            json: json!({ "scan": Value::Null, "failures": [] }),
            text,
            problem: false,
        };
    };
    let mut text = vec![scan_line(s, words)];
    let folders: Vec<String> = s["folders"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| f.as_str().map(|f| shorten(f, PATH_WIDTH)))
        .collect();
    text.push(
        words.text(
            &Message::new(
                "report-scan-terms",
                "{ $scans } scans since the node started; folders: { $folders }",
            )
            .with("scans", count(&s["scans"]))
            .with("folders", folders.join(", ")),
        ),
    );
    let running = s["running"] == true;
    let mut rows = vec![vec![
        words.text(&Message::new("report-col-counter", "Counter")),
        words.text(&Message::new("report-col-running", "Running")),
        words.text(&Message::new("report-col-last", "Last")),
        words.text(&Message::new("report-col-meaning", "Meaning")),
    ]];
    for name in COUNTERS {
        let cell = |v: &Value| {
            if v.is_null() {
                "-".to_string()
            } else {
                count(&v[*name]).to_string()
            }
        };
        rows.push(vec![
            (*name).to_string(),
            cell(&s["current"]),
            cell(&s["last"]),
            words.text(&counter_words(name)),
        ]);
    }
    text.push(String::new());
    text.extend(table(&rows, &[1, 2]));
    if running {
        text.push(words.text(&Message::new(
            "report-scan-live",
            "While a folder is read, the first pass's counters are complete once it is listed; the second pass's grow file by file.",
        )));
    }
    // The failures: the running scan's, else the last one's.
    let source = if running { &s["current"] } else { &s["last"] };
    let failures: Vec<Value> = source["failures"].as_array().cloned().unwrap_or_default();
    let failed = count(&source["failed"]) + count(&source["unreadable"]);
    if !failures.is_empty() {
        let mut rows = vec![vec![
            words.text(&Message::new("report-col-path", "Path")),
            words.text(&Message::new("report-col-reason", "Reason")),
        ]];
        for f in failures.iter().take(limit) {
            rows.push(vec![
                shorten(f["path"].as_str().unwrap_or("?"), PATH_WIDTH),
                f["reason"].as_str().unwrap_or("?").to_string(),
            ]);
        }
        text.push(String::new());
        text.extend(table(&rows, &[]));
    }
    if failed as usize > failures.len().min(limit) {
        text.push(
            words.text(
                &Message::new("report-more", "… and { $n } more")
                    .with("n", failed as usize - failures.len().min(limit)),
            ),
        );
    }
    Built {
        json: json!({
            "running": running,
            "scans": s["scans"],
            "last_ended": s["last_ended"],
            "folders": s["folders"],
            "current": s["current"],
            "last": s["last"],
            "failed": failed,
            "failures": failures,
        }),
        problem: failed > 0,
        text,
    }
}

fn folders(facts: &Facts, words: &Words, limit: usize) -> Built {
    let mut text = Vec::new();
    let mut problem = false;
    for command in [FOLDERS, ANOMALIES] {
        if let Some(e) = unread(facts, command, words) {
            text.push(e);
            problem = true;
        }
    }
    let mut trees = Vec::new();
    for (place, folders) in places(facts) {
        let (name, node) = place_words(&place, facts, words);
        let total = photos_of(&folders);
        text.push(
            words.text(
                &Message::new(
                    "report-folders-place",
                    "{ $node } / { $volume }: { $photos } photos",
                )
                .with("node", node.as_str())
                .with("volume", name.as_str())
                .with("photos", total),
            ),
        );
        // From the deepest folder holding every photo of the place down.
        let top = folders
            .iter()
            .filter(|(_, n)| **n == total)
            .map(|(p, _)| p.as_str())
            .max_by_key(|p| p.len())
            .unwrap_or("");
        let shown: Vec<(&String, &u64)> =
            folders.iter().filter(|(p, _)| p.starts_with(top)).collect();
        let depth = |p: &str| p[top.len()..].matches(['/', '\\']).count();
        let mut rows = Vec::new();
        for (path, n) in shown.iter().take(limit) {
            let indent = "  ".repeat(depth(path));
            let label = if path.as_str() == top {
                shorten(path, PATH_WIDTH)
            } else {
                let leaf = path.rsplit(['/', '\\']).next().unwrap_or(path);
                format!("{indent}{}", shorten(leaf, PATH_WIDTH))
            };
            rows.push(vec![label, n.to_string()]);
        }
        text.extend(table(&rows, &[]));
        if shown.len() > limit {
            text.push(words.text(
                &Message::new("report-more", "… and { $n } more").with("n", shown.len() - limit),
            ));
        }
        trees.push(json!({
            "node": node_key(&place, facts),
            "volume": match &place { Place::Volume(id) => json!(id), _ => Value::Null },
            "remote": matches!(place, Place::Remote(_)),
            "photos": total,
            "folders": folders,
        }));
    }

    // The anomalies.
    let scanning = scanning(facts);
    let names = volumes(facts);
    let list: Vec<Value> = answer(facts, ANOMALIES)
        .and_then(|a| a["anomalies"].as_array())
        .cloned()
        .unwrap_or_default();
    let mut found = Vec::new();
    let mut rows = vec![vec![
        words.text(&Message::new("report-col-anomaly", "Anomaly")),
        words.text(&Message::new("report-col-folder", "Folder")),
        words.text(&Message::new("report-col-photos", "Photos")),
    ]];
    for a in &list {
        let kind = a["kind"].as_str().unwrap_or("?");
        let volume_names: Vec<String> = a["volumes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v["volume"].as_str())
            .map(|id| names.get(id).map_or(id, |(n, _)| n.as_str()).to_string())
            .collect();
        let volume_names = volume_names.join(", ");
        // Mid-scan, a folder on no volume yet is the scan's work, not a problem.
        let transient = kind == "unbound" && scanning;
        let said = match kind {
            "unbound" if transient => Message::new(
                "report-anomaly-unbound-scanning",
                "not yet bound to a volume ({ $volumes }): a scan runs",
            ),
            "unbound" => Message::new(
                "report-anomaly-unbound",
                "counted under no volume and under { $volumes }",
            ),
            "two_volumes" => Message::new(
                "report-anomaly-two-volumes",
                "counted under two volumes: { $volumes }",
            ),
            "missing" => Message::new("report-anomaly-missing", "no longer on disk"),
            "empty" => Message::new("report-anomaly-empty", "empty on disk"),
            _ => Message::new("report-anomaly-other", "{ $kind }").with("kind", kind),
        }
        .with("volumes", volume_names.as_str());
        let photos = count(&a["photos"]);
        if found.len() < limit {
            rows.push(vec![
                words.text(&said),
                shorten(a["path"].as_str().unwrap_or("?"), PATH_WIDTH),
                photos.to_string(),
            ]);
        }
        problem |= !transient;
        found.push(json!({
            "kind": kind,
            "path": a["path"],
            "photos": photos,
            "volumes": a["volumes"],
            "transient": transient,
        }));
    }
    text.push(String::new());
    if list.is_empty() {
        text.push(words.text(&Message::new("report-anomalies-none", "No folder anomaly.")));
    } else {
        text.extend(table(&rows, &[2]));
        let more = list.len().saturating_sub(limit)
            + answer(facts, ANOMALIES).map_or(0, |a| count(&a["more"]) as usize);
        if more > 0 {
            text.push(
                words.text(&Message::new("report-more", "… and { $n } more").with("n", more)),
            );
        }
    }
    let disk_checked = answer(facts, ANOMALIES).is_some_and(|a| a["disk_checked"] == true);
    Built {
        json: json!({
            "places": trees,
            "anomalies": found,
            "scanning": scanning,
            "disk_checked": disk_checked,
        }),
        problem,
        text,
    }
}

/// A node in words: this one, or another by its name (its vault id when
/// unknown).
fn node_words(node: &Value, facts: &Facts, words: &Words) -> String {
    match node.as_str() {
        None => words.text(&Message::new("report-this-node", "this node")),
        Some(vault) => nodes_by_vault(facts)
            .get(vault)
            .map_or_else(|| vault.to_string(), |(name, _)| name.clone()),
    }
}

/// A volume in words: its name, its id when unknown, `-` for none.
fn volume_words(volume: &Value, facts: &Facts) -> String {
    match volume.as_str() {
        None => "-".into(),
        Some(id) => volumes(facts)
            .get(id)
            .map_or_else(|| id.to_string(), |(name, _)| name.clone()),
    }
}

fn duplicates(facts: &Facts, words: &Words, limit: usize) -> Built {
    let mut text = Vec::new();
    let Some(a) = answer(facts, DUPLICATES) else {
        text.extend(unread(facts, DUPLICATES, words));
        return Built {
            json: json!({ "scope": Value::Null, "groups": [], "totals": Value::Null }),
            text,
            problem: true,
        };
    };
    let totals = &a["totals"];
    let local = count(&totals["local"]["groups"]);
    let groups: Vec<Value> = a["groups"].as_array().cloned().unwrap_or_default();
    if count(&totals["groups"]) == 0 {
        text.push(words.text(&Message::new(
            "report-duplicates-none",
            "No exact duplicate.",
        )));
    } else {
        text.push(
            words.text(
                &Message::new(
                    "report-duplicates-local",
                    "Within this node: { $groups } groups, { $extra } extra copies, { $bytes } to reclaim",
                )
                .with("groups", local)
                .with("extra", count(&totals["local"]["extra_copies"]))
                .with(
                    "bytes",
                    helios_cache::size_text(count(&totals["local"]["reclaimable_bytes"])),
                ),
            ),
        );
        text.push(
            words.text(
                &Message::new(
                    "report-duplicates-cross",
                    "Across nodes: { $groups } groups, { $extra } copies on other nodes ({ $bytes }), backups and no problem by themselves",
                )
                .with("groups", count(&totals["cross"]["groups"]))
                .with("extra", count(&totals["cross"]["extra_copies"]))
                .with(
                    "bytes",
                    helios_cache::size_text(count(&totals["cross"]["bytes"])),
                ),
            ),
        );
        let renamed = count(&totals["renamed"]);
        if renamed > 0 {
            text.push(
                words.text(
                    &Message::new(
                        "report-duplicates-renamed",
                        "{ $n } renamed: the same content under another name",
                    )
                    .with("n", renamed),
                ),
            );
        }
        let mut rows = vec![vec![
            "#".to_string(),
            words.text(&Message::new("report-col-kind", "Kind")),
            words.text(&Message::new("report-col-node", "Node")),
            words.text(&Message::new("report-col-volume", "Volume")),
            words.text(&Message::new("report-col-size", "Size")),
            words.text(&Message::new("report-col-master", "Master")),
            words.text(&Message::new("report-col-path", "Path")),
        ]];
        for (n, g) in groups.iter().take(limit).enumerate() {
            let mut kinds = Vec::new();
            if g["local"] == true {
                kinds.push(words.text(&Message::new("report-duplicate-local", "local")));
            }
            if g["cross"] == true {
                kinds.push(words.text(&Message::new("report-duplicate-cross", "across nodes")));
            }
            if g["renamed"] == true {
                kinds.push(words.text(&Message::new("report-duplicate-renamed", "renamed")));
            }
            let files = g["files"].as_array().cloned().unwrap_or_default();
            for (i, f) in files.iter().enumerate() {
                let first = i == 0;
                rows.push(vec![
                    if first {
                        (n + 1).to_string()
                    } else {
                        String::new()
                    },
                    if first {
                        kinds.join(", ")
                    } else {
                        String::new()
                    },
                    node_words(&f["node"], facts, words),
                    volume_words(&f["volume"], facts),
                    if first {
                        helios_cache::size_text(count(&g["size"]))
                    } else {
                        String::new()
                    },
                    if f["master"] == true {
                        words.text(&Message::new("report-master", "master"))
                    } else {
                        String::new()
                    },
                    shorten(f["path"].as_str().unwrap_or("?"), PATH_WIDTH),
                ]);
            }
        }
        text.push(String::new());
        text.extend(table(&rows, &[0, 4]));
        let more = groups.len().saturating_sub(limit) + count(&a["more"]) as usize;
        if more > 0 {
            text.push(
                words.text(&Message::new("report-more", "… and { $n } more").with("n", more)),
            );
        }
    }
    Built {
        json: json!({
            "scope": a["scope"],
            "groups": groups.iter().take(limit).collect::<Vec<_>>(),
            "more": groups.len().saturating_sub(limit) as u64 + count(&a["more"]),
            "totals": totals,
        }),
        // Copies on other nodes are backups: only local ones are a problem.
        problem: local > 0,
        text,
    }
}

/// How many examples a group of the offline report shows as text.
const EXAMPLES: usize = 3;

fn offline(facts: &Facts, words: &Words, limit: usize) -> Built {
    let mut text = Vec::new();
    let Some(a) = answer(facts, OFFLINE) else {
        text.extend(unread(facts, OFFLINE, words));
        return Built {
            json: json!({ "groups": [], "totals": Value::Null }),
            text,
            problem: true,
        };
    };
    let totals = &a["totals"];
    let missing = count(&totals["missing"]);
    if count(&totals["photos"]) == 0 {
        text.push(words.text(&Message::new(
            "report-offline-none",
            "Every photo has a copy this node can read.",
        )));
    } else {
        text.push(
            words.text(
                &Message::new(
                    "report-offline-totals",
                    "{ $photos } photos this node cannot read: { $missing } missing, { $unplugged } on an unplugged volume, { $node } on a node offline, { $remote } only on another node",
                )
                .with("photos", count(&totals["photos"]))
                .with("missing", missing)
                .with("unplugged", count(&totals["volume_unplugged"]))
                .with("node", count(&totals["node_offline"]))
                .with("remote", count(&totals["remote_only"])),
            ),
        );
    }
    let nodes: BTreeMap<String, Value> = answer(facts, NODES)
        .and_then(|a| a["nodes"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|n| Some((n["vault_id"].as_str()?.to_string(), n.clone())))
        .collect();
    let groups: Vec<Value> = a["groups"].as_array().cloned().unwrap_or_default();
    let mut rows = vec![vec![
        words.text(&Message::new("report-col-why", "Why")),
        words.text(&Message::new("report-col-where", "Where")),
        words.text(&Message::new("report-col-photos", "Photos")),
        words.text(&Message::new("report-col-example", "Example")),
    ]];
    let mut out = Vec::new();
    for g in groups.iter().take(limit) {
        let reason = g["reason"].as_str().unwrap_or("?");
        let place = &g["place"];
        let (why, place_said, last_seen) = match reason {
            "missing" => (
                Message::new("report-offline-missing", "file missing on disk"),
                words.text(&Message::new("report-this-node", "this node")),
                Value::Null,
            ),
            "volume_unplugged" => (
                Message::new("report-offline-unplugged", "volume unplugged"),
                volume_words(place, facts),
                Value::Null,
            ),
            "node_offline" => {
                let seen = place
                    .as_str()
                    .and_then(|v| nodes.get(v))
                    .map_or(Value::Null, |n| n["last_seen"].clone());
                let name = node_words(place, facts, words);
                let said = match seen.as_u64() {
                    Some(ms) => words.text(
                        &Message::new("report-node-last-seen", "{ $node }, last seen { $when }")
                            .with("node", name.as_str())
                            .with("when", when(ms / 1000)),
                    ),
                    None => name,
                };
                (
                    Message::new("report-offline-node", "node offline"),
                    said,
                    seen,
                )
            }
            "remote_only" => (
                Message::new("report-offline-remote", "only on another node"),
                node_words(place, facts, words),
                Value::Null,
            ),
            other => (
                Message::new("report-anomaly-other", "{ $kind }").with("kind", other),
                "-".into(),
                Value::Null,
            ),
        };
        let examples = g["examples"].as_array().cloned().unwrap_or_default();
        let shown = examples.len().clamp(1, EXAMPLES);
        for i in 0..shown {
            let example = examples
                .get(i)
                .and_then(|e| e["path"].as_str())
                .map_or_else(String::new, |p| shorten(p, PATH_WIDTH));
            rows.push(if i == 0 {
                vec![
                    words.text(&why),
                    place_said.clone(),
                    count(&g["photos"]).to_string(),
                    example,
                ]
            } else {
                vec![String::new(), String::new(), String::new(), example]
            });
        }
        out.push(json!({
            "reason": reason,
            "place": place,
            "place_name": place_said,
            "last_seen": last_seen,
            "photos": g["photos"],
            "examples": examples.iter().take(limit).collect::<Vec<_>>(),
        }));
    }
    if !groups.is_empty() {
        text.push(String::new());
        text.extend(table(&rows, &[2]));
    }
    Built {
        json: json!({ "groups": out, "totals": totals, "disk_checked": a["disk_checked"] }),
        // Unplugged volumes and offline nodes say where photos are; a
        // file gone from a volume at hand is lost.
        problem: missing > 0,
        text,
    }
}

mod safety;
use safety::{backup, conflicts, unreadable};

#[cfg(test)]
mod tests;
