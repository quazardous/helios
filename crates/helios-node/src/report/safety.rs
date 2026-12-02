//! The reports on the photos' safety: `backup` (the copies against the
//! backup strategy), `conflicts` (the replication conflicts waiting) and
//! `unreadable` (the files that could not be read or decoded).

use helios_core::Message;
use serde_json::{Value, json};

use super::{
    Built, CONFLICTS, COVERAGE, EXAMPLES, Facts, PATH_WIDTH, SCAN, answer, count, node_words,
    nodes_by_vault, shorten, table, unread, volume_words, when,
};
use crate::words::Words;

/// A support class in words.
fn class_words(class: &str) -> Message {
    match class {
        "protected" => Message::new("report-class-protected", "protected"),
        "normal" => Message::new("report-class-normal", "normal"),
        "unsafe" => Message::new("report-class-unsafe", "unsafe"),
        "temporary" => Message::new("report-class-temporary", "temporary"),
        other => Message::new("report-anomaly-other", "{ $kind }").with("kind", other),
    }
}

/// A level in words: its alternatives (`2 normal + 1 protected, one off
/// site`), joined by "or".
fn level_words(level: &Value, words: &Words) -> String {
    let alternatives: Vec<String> = level
        .as_array()
        .into_iter()
        .flatten()
        .map(|alt| {
            let counts: Vec<String> = alt
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(k, _)| k.as_str() != "off_site")
                .map(|(class, n)| format!("{} {}", count(n), words.text(&class_words(class))))
                .collect();
            let said = counts.join(" + ");
            if alt["off_site"] == true {
                words.text(
                    &Message::new("report-backup-off-site", "{ $copies }, one off site")
                        .with("copies", said.as_str()),
                )
            } else {
                said
            }
        })
        .collect();
    if alternatives.is_empty() {
        return "-".into();
    }
    let or = words.text(&Message::new("report-backup-or", "or"));
    alternatives.join(&format!(" {or} "))
}

/// A volume's node in words: a known node's name, else as recorded; `-`
/// when unknown.
fn support_node(node: &Value, facts: &Facts) -> String {
    match node.as_str() {
        None => "-".into(),
        Some(n) => nodes_by_vault(facts)
            .get(n)
            .map_or_else(|| n.to_string(), |(name, _)| name.clone()),
    }
}

/// A time in seconds, `-` when there is none.
fn when_or_dash(v: &Value) -> String {
    v.as_u64().map_or_else(|| "-".into(), when)
}

/// The strategy in force: its line, its rules' table and the totals.
fn strategy_lines(strategy: &Value, totals: &Value, words: &Words) -> Vec<String> {
    let mut text = vec![
        words.text(
            &Message::new(
                "report-backup-strategy",
                "Strategy { $name }: { $copies } verified copies per photo besides the library copy",
            )
            .with("name", strategy["name"].as_str().unwrap_or("?"))
            .with("copies", count(&strategy["copies"])),
        ),
    ];
    let mut rows = vec![vec![
        words.text(&Message::new("report-col-rule", "Rule")),
        words.text(&Message::new("report-col-minimum", "Minimum")),
        words.text(&Message::new("report-col-target", "Target")),
        words.text(&Message::new("report-col-photos", "Photos")),
        words.text(&Message::new("report-col-short", "Short")),
    ]];
    let counts = strategy["counts"].as_array().cloned().unwrap_or_default();
    for rule in strategy["rules"].as_array().into_iter().flatten() {
        let name = rule["name"].as_str().unwrap_or("?");
        let c = counts.iter().find(|c| c["rule"] == name);
        rows.push(vec![
            name.to_string(),
            level_words(&rule["minimum"], words),
            level_words(&rule["target"], words),
            c.map_or(0, |c| count(&c["photos"])).to_string(),
            c.map_or(0, |c| count(&c["below_minimum"])).to_string(),
        ]);
    }
    text.push(String::new());
    text.extend(table(&rows, &[3, 4]));
    text.push(String::new());
    text.push(
        words.text(
            &Message::new(
                "report-backup-totals",
                "{ $photos } photos: { $below } short of their minimum, { $minimum } at their minimum, { $target } at their target",
            )
            .with("photos", count(&totals["photos"]))
            .with("below", count(&totals["below_minimum"]))
            .with("minimum", count(&totals["at_minimum"]))
            .with("target", count(&totals["at_target"])),
        ),
    );
    text
}

/// The photos short of their minimum, by node and volume.
fn short_lines(a: &Value, facts: &Facts, words: &Words, limit: usize) -> Vec<String> {
    let short: Vec<Value> = a["short"].as_array().cloned().unwrap_or_default();
    if short.is_empty() {
        return Vec::new();
    }
    let mut rows = vec![vec![
        words.text(&Message::new("report-col-node", "Node")),
        words.text(&Message::new("report-col-volume", "Volume")),
        words.text(&Message::new("report-col-short", "Short")),
        words.text(&Message::new("report-col-example", "Example")),
    ]];
    for g in short.iter().take(limit) {
        let examples = g["examples"].as_array().cloned().unwrap_or_default();
        for i in 0..examples.len().clamp(1, EXAMPLES) {
            let example = examples
                .get(i)
                .and_then(|e| e["path"].as_str())
                .map_or_else(String::new, |p| shorten(p, PATH_WIDTH));
            rows.push(if i == 0 {
                vec![
                    node_words(&g["node"], facts, words),
                    volume_words(&g["volume"], facts),
                    count(&g["photos"]).to_string(),
                    example,
                ]
            } else {
                vec![String::new(), String::new(), String::new(), example]
            });
        }
    }
    let mut text = vec![String::new()];
    text.extend(table(&rows, &[2]));
    let more = short.len().saturating_sub(limit) + count(&a["more"]) as usize;
    if more > 0 {
        text.push(words.text(&Message::new("report-more", "… and { $n } more").with("n", more)));
    }
    text
}

/// Each support with its copies and when it was last seen.
fn support_lines(supports: &[Value], facts: &Facts, words: &Words, limit: usize) -> Vec<String> {
    if supports.is_empty() {
        return Vec::new();
    }
    let mut rows = vec![vec![
        words.text(&Message::new("report-col-support", "Support")),
        words.text(&Message::new("report-col-node", "Node")),
        words.text(&Message::new("report-col-class", "Class")),
        words.text(&Message::new("report-col-copies", "Copies")),
        words.text(&Message::new("report-col-backups", "Backups")),
        words.text(&Message::new("report-col-verified", "Verified")),
        words.text(&Message::new("report-col-last-seen", "Last seen")),
    ]];
    for v in supports.iter().take(limit) {
        let mut name = v["name"].as_str().unwrap_or("?").to_string();
        if v["destination"] == true {
            name.push_str(" *");
        }
        rows.push(vec![
            name,
            support_node(&v["node"], facts),
            v["class"]
                .as_str()
                .map_or_else(|| "-".into(), |c| words.text(&class_words(c))),
            count(&v["copies"]).to_string(),
            count(&v["backup_copies"]).to_string(),
            count(&v["verified"]).to_string(),
            when_or_dash(&v["last_seen"]),
        ]);
    }
    let mut text = vec![String::new()];
    text.extend(table(&rows, &[3, 4, 5]));
    if supports.iter().any(|v| v["destination"] == true) {
        text.push(words.text(&Message::new(
            "report-backup-destination",
            "* a destination of the strategy",
        )));
    }
    text
}

/// Each card, and whether it is safe to format.
fn card_lines(cards: &[Value], words: &Words, limit: usize) -> Vec<String> {
    if cards.is_empty() {
        return Vec::new();
    }
    let mut rows = vec![vec![
        words.text(&Message::new("report-col-card", "Card")),
        words.text(&Message::new("report-col-photos", "Photos")),
        words.text(&Message::new("report-col-short", "Short")),
        words.text(&Message::new("report-col-safe", "Safe to format")),
    ]];
    for c in cards.iter().take(limit) {
        rows.push(vec![
            c["name"].as_str().unwrap_or("?").to_string(),
            count(&c["photos"]).to_string(),
            count(&c["short"]).to_string(),
            words.text(&if c["safe"] == true {
                Message::new("report-yes", "yes")
            } else {
                Message::new("report-no", "no")
            }),
        ]);
    }
    let mut text = vec![String::new()];
    text.extend(table(&rows, &[1, 2]));
    text
}

pub(super) fn backup(facts: &Facts, words: &Words, limit: usize) -> Built {
    let Some(a) = answer(facts, COVERAGE) else {
        return Built {
            json: json!({ "strategy": Value::Null, "short": [], "supports": [], "cards": [],
                          "problems": ["not_read"] }),
            text: unread(facts, COVERAGE, words).into_iter().collect(),
            problem: true,
        };
    };
    let strategy = &a["strategy"];
    let totals = &a["totals"];
    let mut problems: Vec<&str> = Vec::new();
    let mut text = Vec::new();
    if strategy.is_null() {
        problems.push("no_strategy");
        text.push(words.text(&Message::new(
            "report-backup-none",
            "No backup strategy is set: each photo has its library copy only, and a dead disk loses it.",
        )));
        text.push(words.text(&Message::new(
            "report-backup-none-hint",
            "Hint: set one in the Settings app (Backup › Strategy), or with the `storage.strategy.set` command.",
        )));
    } else {
        text.extend(strategy_lines(strategy, totals, words));
        if count(&totals["below_minimum"]) > 0 {
            problems.push("short");
        }
    }
    text.extend(short_lines(a, facts, words, limit));
    let supports: Vec<Value> = a["supports"].as_array().cloned().unwrap_or_default();
    text.extend(support_lines(&supports, facts, words, limit));
    let cards: Vec<Value> = a["cards"].as_array().cloned().unwrap_or_default();
    text.extend(card_lines(&cards, words, limit));
    let short: Vec<Value> = a["short"].as_array().cloned().unwrap_or_default();
    Built {
        json: json!({
            "strategy": strategy,
            "totals": totals,
            "short": short.iter().take(limit).collect::<Vec<_>>(),
            "more": short.len().saturating_sub(limit) as u64 + count(&a["more"]),
            "supports": supports,
            "cards": cards,
            "problems": problems,
        }),
        problem: !problems.is_empty(),
        text,
    }
}

/// A conflict's value in a cell: a string as it is, anything else as
/// JSON.
fn value_words(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "-".into(),
        other => other.to_string(),
    }
}

/// A conflict's side in a cell: its value, the node that wrote it and
/// when.
fn side_words(side: &Value) -> String {
    let at = side["at"]
        .as_u64()
        .map_or_else(|| "-".into(), |ms| when(ms / 1000));
    format!(
        "{} ({}, {at})",
        shorten(&value_words(&side["value"]), PATH_WIDTH / 2),
        side["name"].as_str().unwrap_or("?")
    )
}

pub(super) fn conflicts(facts: &Facts, words: &Words, limit: usize) -> Built {
    let Some(a) = answer(facts, CONFLICTS) else {
        return Built {
            json: json!({ "decisions": [], "waiting": 0 }),
            text: unread(facts, CONFLICTS, words).into_iter().collect(),
            problem: true,
        };
    };
    let decisions: Vec<Value> = a["decisions"].as_array().cloned().unwrap_or_default();
    let mut text = Vec::new();
    if decisions.is_empty() {
        text.push(words.text(&Message::new(
            "report-conflicts-none",
            "No conflict waiting.",
        )));
    } else {
        text.push(
            words.text(
                &Message::new(
                    "report-conflicts-waiting",
                    "{ $n } conflicts waiting: each keeps the latest write unless the other side is chosen",
                )
                .with("n", decisions.len()),
            ),
        );
        let mut rows = vec![vec![
            words.text(&Message::new("report-col-group", "Group")),
            words.text(&Message::new("report-col-field", "Field")),
            words.text(&Message::new("report-col-default", "Kept by default")),
            words.text(&Message::new("report-col-other", "Other side")),
        ]];
        for d in decisions.iter().take(limit) {
            let field = match (d["photo"].as_str(), d["field"].as_str()) {
                (Some(photo), Some(field)) => {
                    let short: String = photo.chars().take(12).collect();
                    format!("{field} ({short})")
                }
                _ => shorten(
                    &format!(
                        "{} {}",
                        d["kind"].as_str().unwrap_or("?"),
                        d["key"].as_str().unwrap_or("")
                    ),
                    PATH_WIDTH / 2,
                ),
            };
            rows.push(vec![
                d["group"].as_str().unwrap_or("?").to_string(),
                field,
                side_words(&d["winner"]),
                side_words(&d["other"]),
            ]);
        }
        text.push(String::new());
        text.extend(table(&rows, &[]));
        if decisions.len() > limit {
            text.push(
                words.text(
                    &Message::new("report-more", "… and { $n } more")
                        .with("n", decisions.len() - limit),
                ),
            );
        }
    }
    Built {
        json: json!({
            "decisions": decisions.iter().take(limit).collect::<Vec<_>>(),
            "waiting": decisions.len(),
        }),
        problem: !decisions.is_empty(),
        text,
    }
}

/// The files a scan status lists as failed: the running scan's first,
/// then the last one's, each path once, with when (`null`: the scan
/// running now); and how many failed in all.
fn failed_files(s: &Value) -> (Vec<Value>, u64) {
    let running = s["running"] == true;
    let mut files: Vec<Value> = Vec::new();
    let mut failed = 0;
    let mut sources = vec![(&s["last"], s["last_ended"].clone())];
    if running {
        sources.insert(0, (&s["current"], Value::Null));
    }
    for (counts, at) in sources {
        if counts.is_null() {
            continue;
        }
        failed = failed.max(count(&counts["failed"]) + count(&counts["unreadable"]));
        for f in counts["failures"].as_array().into_iter().flatten() {
            if files.iter().any(|g| g["path"] == f["path"]) {
                continue;
            }
            files.push(json!({
                "path": f["path"],
                "node": Value::Null,
                "error": f["reason"],
                "when": at,
            }));
        }
    }
    let failed = failed.max(files.len() as u64);
    (files, failed)
}

pub(super) fn unreadable(facts: &Facts, words: &Words, limit: usize) -> Built {
    let Some(s) = answer(facts, SCAN) else {
        let mut text = vec![words.text(&Message::new(
            "report-scan-none",
            "Scan: this node has no folder scan",
        ))];
        text.extend(unread(facts, SCAN, words));
        return Built {
            json: json!({ "files": [], "failed": 0 }),
            text,
            problem: false,
        };
    };
    let (files, failed) = failed_files(s);
    let mut text = Vec::new();
    if failed == 0 {
        text.push(words.text(&Message::new(
            "report-unreadable-none",
            "Every file the scans met could be read.",
        )));
    } else {
        text.push(
            words.text(
                &Message::new(
                    "report-unreadable-count",
                    "{ $n } files or folders could not be read or decoded",
                )
                .with("n", failed),
            ),
        );
        let this_node = words.text(&Message::new("report-this-node", "this node"));
        let now = words.text(&Message::new("report-unreadable-running", "this scan"));
        let mut rows = vec![vec![
            words.text(&Message::new("report-col-path", "Path")),
            words.text(&Message::new("report-col-node", "Node")),
            words.text(&Message::new("report-col-error", "Error")),
            words.text(&Message::new("report-col-when", "When")),
        ]];
        for f in files.iter().take(limit) {
            rows.push(vec![
                shorten(f["path"].as_str().unwrap_or("?"), PATH_WIDTH),
                this_node.clone(),
                f["error"].as_str().unwrap_or("?").to_string(),
                f["when"].as_u64().map_or_else(|| now.clone(), when),
            ]);
        }
        text.push(String::new());
        text.extend(table(&rows, &[]));
        let shown = files.len().min(limit) as u64;
        if failed > shown {
            text.push(
                words.text(
                    &Message::new("report-more", "… and { $n } more").with("n", failed - shown),
                ),
            );
        }
    }
    Built {
        json: json!({
            "files": files.iter().take(limit).collect::<Vec<_>>(),
            "failed": failed,
        }),
        problem: failed > 0,
        text,
    }
}
