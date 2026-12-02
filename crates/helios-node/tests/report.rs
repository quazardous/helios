//! `helios report` on a vault at rest, the node started for it: the
//! reports' exit codes, `--list`, `--json` and the French text.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("helios-report-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn s(&self, name: &str) -> String {
        self.0.join(name).to_str().unwrap().to_string()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn picture(path: &Path, shade: u8) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    image::RgbImage::from_fn(32, 24, |x, y| {
        image::Rgb([(x * 7) as u8 ^ shade, (y * 9) as u8, shade])
    })
    .save(path)
    .unwrap();
}

/// Runs `helios` in `lang`: exit code, stdout, stderr.
fn helios(lang: &str, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_helios"))
        .args(args)
        // The node the command starts on the vault exits soon after.
        .env("HELIOS_IDLE_EXIT", "2")
        .env("HELIOS_LANG", lang)
        .env_remove("HELIOS_NODE")
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

#[test]
fn the_list_and_a_wrong_name_need_no_node() {
    let (code, out, err) = helios("en", &["report", "--list"]);
    assert_eq!(code, 0, "{err}");
    let names: Vec<&str> = out
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .collect();
    assert_eq!(
        names,
        [
            "summary",
            "scan",
            "folders",
            "duplicates",
            "offline",
            "backup",
            "conflicts",
            "unreadable"
        ],
        "{out}"
    );
    let (code, out, _) = helios("fr", &["report", "--list"]);
    assert_eq!(code, 0);
    assert!(out.contains("l’arborescence des dossiers"), "{out}");

    let (code, _, err) = helios(
        "en",
        &["report", "summary,nope", "--vault", "/nowhere/v.db"],
    );
    assert_eq!(code, 2, "{err}");
    assert!(
        err.contains(
            "unknown report `nope`: the reports are summary, scan, folders, duplicates, offline, \
             backup, conflicts, unreadable"
        ),
        "{err}"
    );
    let (code, _, err) = helios("en", &["report", "summary", "--limit", "0"]);
    assert_eq!(code, 2, "{err}");
    let (code, _, err) = helios("en", &["report"]);
    assert_eq!(code, 2, "{err}");
}

#[test]
fn a_clean_library_exits_0_and_a_folder_gone_exits_1() {
    let p = Place::new("library");
    let roll = p.0.join("roll");
    picture(&roll.join("a.png"), 0);
    picture(&roll.join("trip/b.png"), 80);
    let vault = p.s("vault.db");
    let (code, out, err) = helios("en", &["import", "--vault", &vault, roll.to_str().unwrap()]);
    assert_eq!(code, 0, "{out}{err}");

    let (code, out, err) = helios("en", &["report", "summary,folders", "--vault", &vault]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("== summary =="), "{out}");
    assert!(
        out.contains("2 photos: 2 present, 0 offline, 0 missing"),
        "{out}"
    );
    assert!(out.contains("No folder anomaly."), "{out}");

    // The trip folder gone from disk: the folders report says so.
    std::fs::remove_dir_all(roll.join("trip")).unwrap();
    let (code, out, err) = helios("en", &["report", "folders", "--vault", &vault, "--json"]);
    assert_eq!(code, 1, "{out}{err}");
    let doc: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(doc["problem"], true);
    let anomalies = &doc["reports"]["folders"]["anomalies"];
    assert_eq!(anomalies[0]["kind"], "missing", "{doc}");
    assert_eq!(
        anomalies[0]["path"],
        roll.join("trip").to_str().unwrap(),
        "{doc}"
    );

    // In French.
    let (code, out, _) = helios("fr", &["report", "folders", "--vault", &vault]);
    assert_eq!(code, 1);
    assert!(out.contains("n’est plus sur le disque"), "{out}");
}

#[test]
fn a_local_duplicate_and_a_missing_file_exit_1() {
    let p = Place::new("copies");
    let roll = p.0.join("roll");
    picture(&roll.join("a.png"), 0);
    picture(&roll.join("b.png"), 80);
    let vault = p.s("vault.db");
    let (code, out, err) = helios("en", &["import", "--vault", &vault, roll.to_str().unwrap()]);
    assert_eq!(code, 0, "{out}{err}");

    let (code, out, err) = helios("en", &["report", "duplicates,offline", "--vault", &vault]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("No exact duplicate."), "{out}");
    assert!(
        out.contains("Every photo has a copy this node can read."),
        "{out}"
    );

    // The same content kept under another name: a local renamed pair.
    let inbox = p.0.join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    std::fs::copy(roll.join("a.png"), inbox.join("copy-of-a.png")).unwrap();
    let (code, out, err) = helios(
        "en",
        &[
            "import",
            "--vault",
            &vault,
            "--duplicates",
            "keep",
            inbox.to_str().unwrap(),
        ],
    );
    assert_eq!(code, 0, "{out}{err}");
    let (code, out, err) = helios(
        "en",
        &[
            "report",
            "duplicates",
            "--local",
            "--vault",
            &vault,
            "--json",
        ],
    );
    assert_eq!(code, 1, "{out}{err}");
    let doc: Value = serde_json::from_str(&out).unwrap();
    let report = &doc["reports"]["duplicates"];
    assert_eq!(report["scope"], "local", "{doc}");
    assert_eq!(report["totals"]["local"]["groups"], 1, "{doc}");
    assert_eq!(report["totals"]["renamed"], 1, "{doc}");
    let files = report["groups"][0]["files"].as_array().unwrap();
    assert_eq!(files.len(), 2, "{doc}");
    assert_eq!(
        files.iter().filter(|f| f["master"] == true).count(),
        1,
        "one copy read: {doc}"
    );
    // Across nodes only: none here, no problem.
    let (code, out, err) = helios(
        "en",
        &["report", "duplicates", "--cross", "--vault", &vault],
    );
    assert_eq!(code, 0, "{out}{err}");

    // A file gone from disk: the photo is out of reach, a problem.
    std::fs::remove_file(roll.join("b.png")).unwrap();
    let (code, out, err) = helios("en", &["report", "offline", "--vault", &vault, "--json"]);
    assert_eq!(code, 1, "{out}{err}");
    let doc: Value = serde_json::from_str(&out).unwrap();
    let report = &doc["reports"]["offline"];
    assert_eq!(report["totals"]["missing"], 1, "{doc}");
    assert_eq!(report["groups"][0]["reason"], "missing", "{doc}");
    assert_eq!(
        report["groups"][0]["examples"][0]["path"],
        roll.join("b.png").to_str().unwrap(),
        "{doc}"
    );
    let (code, out, _) = helios("fr", &["report", "offline", "--vault", &vault]);
    assert_eq!(code, 1);
    assert!(out.contains("fichier manquant sur le disque"), "{out}");
}

#[test]
fn no_backup_strategy_exits_1_and_no_conflict_nor_unreadable_file_exits_0() {
    let p = Place::new("backup");
    let roll = p.0.join("roll");
    picture(&roll.join("a.png"), 0);
    let vault = p.s("vault.db");
    let (code, out, err) = helios("en", &["import", "--vault", &vault, roll.to_str().unwrap()]);
    assert_eq!(code, 0, "{out}{err}");

    let (code, out, err) = helios("en", &["report", "backup", "--vault", &vault, "--json"]);
    assert_eq!(code, 1, "{out}{err}");
    let doc: Value = serde_json::from_str(&out).unwrap();
    let report = &doc["reports"]["backup"];
    assert_eq!(report["strategy"], Value::Null, "{doc}");
    assert_eq!(
        report["problems"],
        serde_json::json!(["no_strategy"]),
        "{doc}"
    );
    assert_eq!(report["totals"]["photos"], 1, "{doc}");
    let (code, out, _) = helios("fr", &["report", "backup", "--vault", &vault]);
    assert_eq!(code, 1);
    assert!(
        out.contains("Aucune stratégie de sauvegarde n’est définie"),
        "{out}"
    );

    let (code, out, err) = helios(
        "en",
        &[
            "report",
            "conflicts,unreadable",
            "--vault",
            &vault,
            "--json",
        ],
    );
    assert_eq!(code, 0, "{out}{err}");
    let doc: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(doc["reports"]["conflicts"]["waiting"], 0, "{doc}");
    assert_eq!(doc["reports"]["unreadable"]["failed"], 0, "{doc}");
}
