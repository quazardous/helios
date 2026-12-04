//! Library operations end to end on fixture files: import with
//! duplicates, copies renamed with their sidecars, the job's events, the
//! perceptual signals, and stack suggestions accepted and dissolved.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use helios_core::Bus;
use helios_core::jobs::Jobs;
use helios_library::import::{self, Duplicates, Layout, Options, Placement};
use helios_library::rename::Pattern;
use helios_library::signals::{self, Signals, distance};
use helios_library::stacks::{self, Resolvers, Status};
use helios_vault::{ImageId, MemoryStore, Vault};
use serde_json::Value;

struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("helios-library-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A 64 x 48 picture of a scene, stripes over a slope: `kind` 0 rises to
/// the right, any other falls; `gain` scales it, `noise` adds a small
/// pattern of its own.
fn picture(path: &Path, kind: u32, gain: f32, noise: u32) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    image::RgbImage::from_fn(64, 48, |x, y| {
        let slope = if kind == 0 { x * 2 } else { (63 - x) * 2 };
        let base = (slope + y) as f32 + if (y / 6) % 2 == 0 { 0.0 } else { 30.0 };
        let wobble = ((x * 31 + y * 17 + noise * 13) % 3) as f32 * noise.min(1) as f32;
        let v = (base * gain + wobble).clamp(0.0, 255.0) as u8;
        image::Rgb([v, v.saturating_add(10), v / 2])
    })
    .save(path)
    .unwrap();
}

fn vault() -> Vault<MemoryStore> {
    Vault::new(MemoryStore::default())
}

fn run(
    vault: &Vault<MemoryStore>,
    bus: Option<Arc<Bus>>,
    sources: &[PathBuf],
    options: &Options,
) -> (import::Report, Vec<Value>) {
    let jobs = Jobs::new(bus.unwrap_or_default());
    let mut lines = Vec::new();
    let report = import::import(vault, &jobs, sources, options, 1000, &mut |l: &Value| {
        lines.push(l.clone());
    })
    .unwrap();
    (report, lines)
}

fn status_of<'a>(lines: &'a [Value], path: &Path) -> &'a str {
    lines
        .iter()
        .find(|l| l["path"] == serde_json::json!(path))
        .unwrap_or_else(|| panic!("no line for {}: {lines:?}", path.display()))["status"]
        .as_str()
        .unwrap()
}

#[test]
fn a_folder_with_duplicates_imports_each_content_once_and_deletes_nothing() {
    let p = Place::new("duplicates");
    let roll = p.join("roll");
    picture(&roll.join("a.png"), 0, 1.0, 0);
    picture(&roll.join("b.png"), 1, 1.0, 0);
    // The same file twice in the source, in a subfolder.
    std::fs::create_dir_all(roll.join("sub")).unwrap();
    std::fs::copy(roll.join("a.png"), roll.join("sub/a-again.png")).unwrap();
    std::fs::write(roll.join("notes.txt"), "not an image").unwrap();
    let vault = vault();
    let (report, lines) = run(
        &vault,
        None,
        std::slice::from_ref(&roll),
        &Options::default(),
    );
    assert_eq!(
        (report.files, report.added, report.skipped),
        (3, 2, 1),
        "{lines:?}"
    );
    let again = lines
        .iter()
        .find(|l| l["status"] == "skipped")
        .expect("the second copy is skipped");
    assert_eq!(again["duplicate"]["of"], "source");
    assert_eq!(
        again["duplicate"]["first"],
        serde_json::json!(roll.join("a.png"))
    );
    assert_eq!(vault.images().unwrap().len(), 2);
    // Every image got its signals.
    for image in vault.images().unwrap() {
        let s = vault.signals(&image.id).unwrap().expect("signals kept");
        assert!(s["phash"].is_string(), "{s}");
        assert_eq!(s["taken_from"], "file");
    }

    // Again: what is known at its place is unchanged, nothing is read twice.
    let (report, lines) = run(
        &vault,
        None,
        std::slice::from_ref(&roll),
        &Options::default(),
    );
    assert_eq!(
        (report.unchanged, report.skipped, report.added),
        (2, 1, 0),
        "{lines:?}"
    );

    // A copy elsewhere of an image the library has: skip, ask, keep.
    let other = p.join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::copy(roll.join("b.png"), other.join("b-copy.png")).unwrap();
    let copy = other.join("b-copy.png");
    let (_, lines) = run(
        &vault,
        None,
        std::slice::from_ref(&other),
        &Options::default(),
    );
    assert_eq!(status_of(&lines, &copy), "skipped");
    assert_eq!(lines[0]["duplicate"]["of"], "library");
    let ask = Options {
        duplicates: Duplicates::Ask,
        ..Options::default()
    };
    let (report, lines) = run(&vault, None, std::slice::from_ref(&other), &ask);
    assert_eq!(report.asked, 1);
    assert_eq!(status_of(&lines, &copy), "asked");
    let id = ImageId::from_hex(lines[0]["id"].as_str().unwrap()).unwrap();
    assert_eq!(vault.locations(&id).unwrap().len(), 1);
    let keep = Options {
        duplicates: Duplicates::Keep,
        ..Options::default()
    };
    let (_, lines) = run(&vault, None, std::slice::from_ref(&other), &keep);
    assert_eq!(status_of(&lines, &copy), "located");
    assert_eq!(vault.locations(&id).unwrap().len(), 2);
    assert_eq!(vault.images().unwrap().len(), 2);
    // Nothing was deleted.
    for f in ["a.png", "b.png", "sub/a-again.png"] {
        assert!(roll.join(f).exists(), "{f}");
    }
    assert!(copy.exists());
}

#[test]
fn a_copy_is_filed_by_its_layout_and_named_by_its_pattern() {
    let noon = signals::exif_time("2024:06:01 12:00:00", None).unwrap();
    for (layout, folder) in [
        (Layout::Day, "2024/2024-06-01"),
        (Layout::Month, "2024/2024-06"),
        (Layout::Year, "2024"),
        (Layout::Flat, ""),
    ] {
        let p = Place::new(&format!("layout-{}", layout.as_str()));
        let src = p.join("photos");
        picture(&src.join("IMG_0042.png"), 0, 1.0, 0);
        let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs_f64(noon);
        std::fs::File::options()
            .write(true)
            .open(src.join("IMG_0042.png"))
            .unwrap()
            .set_modified(when)
            .unwrap();
        let library = p.join("library");
        let options = Options {
            placement: Placement::Copy {
                into: Some(library.clone()),
            },
            rename: Some(Pattern::parse("{date}_{stem}").unwrap()),
            layout,
            ..Options::default()
        };
        let vault = vault();
        let (report, lines) = run(&vault, None, std::slice::from_ref(&src), &options);
        assert_eq!(report.copied, 1, "{lines:?}");
        let to = library.join(folder).join("20240601_IMG_0042.png");
        assert!(to.exists(), "{layout:?}: {lines:?}");
        assert_eq!(layout, Layout::parse(layout.as_str()).unwrap());
    }
    assert_eq!(Layout::Flat.folder(None), PathBuf::new());
    assert_eq!(Layout::Month.folder(None), PathBuf::from("undated"));
    assert!(Layout::parse("week").is_err());
}

#[test]
fn a_card_is_copied_renamed_with_its_sidecars_as_a_job() {
    let p = Place::new("card");
    let card = p.join("card");
    let dcim = card.join("DCIM/100TEST");
    picture(&dcim.join("IMG_0001.png"), 0, 1.0, 0);
    picture(&dcim.join("IMG_0002.png"), 1, 1.0, 0);
    std::fs::write(dcim.join("IMG_0001.png.xmp"), "<x:xmpmeta/>").unwrap();
    std::fs::write(dcim.join("IMG_0001_01.png.xmp"), "<x:xmpmeta/>").unwrap();
    // Shot on 2024-06-01 at noon, as the files' dates say.
    let noon = signals::exif_time("2024:06:01 12:00:00", None).unwrap();
    for f in ["IMG_0001.png", "IMG_0002.png"] {
        let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs_f64(noon);
        std::fs::File::options()
            .write(true)
            .open(dcim.join(f))
            .unwrap()
            .set_modified(when)
            .unwrap();
    }
    assert_eq!(import::source_kind(&card).0, "card");
    let library = p.join("library");
    // A name taken by another file is never written over.
    let day = library.join("2024/2024-06-01");
    std::fs::create_dir_all(&day).unwrap();
    std::fs::write(day.join("20240601-0001.png"), "someone else's").unwrap();
    let bus = Arc::new(Bus::new());
    let options = Options {
        placement: Placement::Copy {
            into: Some(library.clone()),
        },
        rename: Some(Pattern::parse("{date}-{seq}").unwrap()),
        ..Options::default()
    };
    let vault = vault();
    let (report, lines) = run(
        &vault,
        Some(bus.clone()),
        std::slice::from_ref(&card),
        &options,
    );
    assert_eq!(
        (report.added, report.copied, report.sidecars),
        (2, 2, 2),
        "{lines:?}"
    );
    let first = day.join("20240601-0001-1.png");
    assert!(first.exists(), "{lines:?}");
    assert!(day.join("20240601-0002.png").exists());
    assert_eq!(
        std::fs::read_to_string(day.join("20240601-0001.png")).unwrap(),
        "someone else's"
    );
    assert!(day.join("20240601-0001-1.png.xmp").exists());
    assert!(day.join("20240601-0001-1_01.png.xmp").exists());
    // The copy is the image, and the card's file it was read from is
    // noted where it is; the card is left as it was.
    let id = ImageId::from_hex(lines[0]["id"].as_str().unwrap()).unwrap();
    let mut at: Vec<PathBuf> = vault
        .locations(&id)
        .unwrap()
        .into_iter()
        .map(|l| l.path)
        .collect();
    at.sort();
    let mut want = vec![first, dcim.join("IMG_0001.png")];
    want.sort();
    assert_eq!(at, want);
    assert!(dcim.join("IMG_0001.png").exists());
    // The library folder is remembered for the next copy.
    assert_eq!(import::library_root(&vault).unwrap(), Some(library.clone()));

    let events = bus.since(0);
    let kinds: Vec<&str> = events
        .iter()
        .map(|e| e.kind)
        .filter(|k| k.starts_with("helios.job.") && *k != "helios.job.log")
        .collect();
    assert_eq!(
        kinds,
        [
            "helios.job.started",
            "helios.job.progress",
            "helios.job.progress",
            "helios.job.progress",
            "helios.job.finished"
        ]
    );
    let started = &events
        .iter()
        .find(|e| e.kind == "helios.job.started")
        .unwrap()
        .payload;
    assert_eq!(started["kind"], "import");
    assert_eq!(started["total"], 2);
    let progress: Vec<&Value> = events
        .iter()
        .filter(|e| e.kind == "helios.job.progress")
        .map(|e| &e.payload)
        .collect();
    assert_eq!(progress[0]["done"], 0);
    assert_eq!(progress[0]["item"], "IMG_0001.png");
    assert_eq!(progress[2]["done"], 2);
    let log: Vec<&str> = events
        .iter()
        .filter(|e| e.kind == "helios.job.log")
        .filter_map(|e| e.payload["text"].as_str())
        .collect();
    assert!(
        log.iter().any(|l| l.ends_with("IMG_0001.png: added")),
        "{log:?}"
    );

    // Renaming in place is refused: a referenced file stays as it is.
    let refused = import::import(
        &vault,
        &Jobs::new(bus.clone()),
        &[card],
        &Options {
            rename: options.rename.clone(),
            ..Options::default()
        },
        1000,
        &mut |_: &Value| {},
    );
    assert!(refused.is_err());
    assert!(bus.since(0).iter().any(|e| e.kind == "helios.job.failed"));
}

#[test]
fn near_identical_pictures_hash_alike_and_another_scene_does_not() {
    let p = Place::new("signals");
    let (a, b, c, d) = (
        p.join("a.png"),
        p.join("b.png"),
        p.join("c.png"),
        p.join("d.png"),
    );
    picture(&a, 0, 1.0, 0);
    // The same scene with a little noise, then brighter.
    picture(&b, 0, 1.0, 1);
    picture(&c, 0, 1.15, 0);
    picture(&d, 1, 1.0, 0);
    let s: Vec<Signals> = [&a, &b, &c, &d]
        .iter()
        .map(|f| signals::measure(f).unwrap())
        .collect();
    let h: Vec<u64> = s.iter().map(|s| s.hash().unwrap()).collect();
    assert!(distance(h[0], h[1]) <= 4, "noise: {}", distance(h[0], h[1]));
    assert!(
        distance(h[0], h[2]) <= 10,
        "brighter: {}",
        distance(h[0], h[2])
    );
    assert!(
        distance(h[0], h[3]) > 16,
        "another scene: {}",
        distance(h[0], h[3])
    );
    assert_eq!(s[0].hashed.as_deref(), Some("picture"));
    assert!(s.iter().all(|s| s.sharpness.is_some_and(|v| v > 0.0)));
}

/// An image of its own in the vault (a small file), with these signals.
fn image_with(vault: &Vault<MemoryStore>, dir: &Path, n: u32, signals: &Signals) -> ImageId {
    let file = dir.join(format!("{n}.raw"));
    std::fs::write(&file, format!("frame {n}")).unwrap();
    let id = vault.import_file(&file, 1).unwrap();
    let doc = serde_json::to_value(signals).unwrap();
    vault.set_signals(&id, Some(&doc)).unwrap();
    id
}

fn shot(taken: f64, hash: u64, sharpness: f64, bias: f64) -> Signals {
    Signals {
        phash: Some(format!("{hash:016x}")),
        taken: Some(taken),
        taken_from: Some("exif".into()),
        exposure_time: Some(0.01),
        aperture: Some(4.0),
        iso: Some(100.0),
        exposure_bias: Some(bias),
        sharpness: Some(sharpness),
        ..Signals::default()
    }
}

#[test]
fn a_burst_and_a_bracket_are_suggested_accepted_and_dissolved() {
    let p = Place::new("stacks");
    let vault = vault();
    let bus = Bus::new();
    let base: u64 = 0xF0F0_F0F0_0F0F_0F0F;
    // A burst: three frames half a second apart, a bit or two apart, the
    // middle one sharpest.
    let burst = [
        image_with(&vault, &p.0, 1, &shot(0.0, base, 1.0, 0.0)),
        image_with(&vault, &p.0, 2, &shot(0.5, base ^ 0b1, 3.0, 0.0)),
        image_with(&vault, &p.0, 3, &shot(1.0, base ^ 0b11, 2.0, 0.0)),
    ];
    // Alone, a minute later.
    let alone = image_with(&vault, &p.0, 4, &shot(60.0, base, 5.0, 0.0));
    // A bracket: -1, 0, +1 EV, hashes further apart than a burst allows
    // but within the bracket's threshold.
    let wide = 0x0000_0000_0000_0FFF_u64; // 12 bits
    let bracket = [
        image_with(&vault, &p.0, 5, &shot(120.0, base, 1.0, -1.0)),
        image_with(&vault, &p.0, 6, &shot(120.3, base ^ wide, 4.0, 0.0)),
        image_with(&vault, &p.0, 7, &shot(120.6, base, 2.0, 1.0)),
    ];
    // Right after the bracket, another scene entirely.
    let other = image_with(&vault, &p.0, 8, &shot(121.0, !base, 9.0, 0.0));

    let resolvers = Resolvers::default();
    let d = stacks::suggest(&vault, Some(&bus), &resolvers, "rules", &[], 50).unwrap();
    assert_eq!(d.status, Status::Proposed);
    assert_eq!(d.proposal.model.name, "rules");
    let groups = &d.proposal.groups;
    assert_eq!(groups.len(), 2, "{groups:?}");
    let hex = |ids: &[ImageId]| ids.iter().map(ImageId::hex).collect::<Vec<_>>();
    assert_eq!(groups[0].members, hex(&burst[..]));
    assert_eq!(groups[0].kind, "burst");
    assert_eq!(groups[0].best, burst[1].hex());
    assert_eq!(groups[1].members, hex(&bracket[..]));
    assert_eq!(groups[1].kind, "bracket");
    assert_eq!(groups[1].best, bracket[1].hex());
    for loner in [alone, other] {
        assert!(groups.iter().all(|g| !g.members.contains(&loner.hex())));
    }
    // Nothing applied yet.
    assert!(vault.stacks().unwrap().is_empty());
    assert!(stacks::suggest(&vault, None, &resolvers, "a-model", &[], 50).is_err());

    // Only the burst is taken: a correction of the proposal.
    let answered = stacks::accept(&vault, Some(&bus), &d.id, Some(&[0][..]), "user", 60).unwrap();
    assert_eq!(answered.status, Status::Accepted);
    let answer = answered.answer.as_ref().unwrap();
    assert_eq!(answer.groups, [0]);
    let recorded = serde_json::to_value(answer).unwrap();
    assert_eq!(recorded["by"], "corrected");
    assert_eq!(recorded["model"]["name"], "rules");
    let made = vault.stacks().unwrap();
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].top, burst[1].hex());
    assert_eq!(made[0].who, format!("decision:{}", d.id));
    assert!(stacks::accept(&vault, None, &d.id, None, "user", 61).is_err());
    assert_eq!(stacks::decisions(&vault).unwrap(), [answered]);
    assert!(
        bus.since(0)
            .iter()
            .filter(|e| e.kind == "helios.library.decision")
            .count()
            >= 2
    );

    // Asked again, the stacked burst is left out; declining makes nothing.
    let again = stacks::suggest(&vault, None, &resolvers, "rules", &[], 70).unwrap();
    assert_eq!(again.proposal.groups.len(), 1);
    assert_eq!(again.left_out.len(), 3);
    let declined = stacks::decline(&vault, None, &again.id, "user", 71).unwrap();
    assert_eq!(declined.status, Status::Declined);
    assert_eq!(vault.stacks().unwrap().len(), 1);

    // Dissolving keeps every image.
    let gone = vault.dissolve_stack(&made[0].id).unwrap();
    assert_eq!(gone.members, hex(&burst[..]));
    assert!(vault.stacks().unwrap().is_empty());
    assert_eq!(vault.images().unwrap().len(), 8);
}

/// An import is a job egui-pop's jobs model follows: its progress, then
/// cancelled from it after its first file, with the files done imported
/// and no half-written copy left.
#[test]
fn an_import_shows_in_the_jobs_model_and_is_cancelled_midway() {
    use egui_pop_model::jobs::{Incoming, JobEventKind, JobState, Jobs as Model};

    let p = Place::new("cancel");
    let roll = p.join("roll");
    for (name, kind, gain) in [("a.png", 0, 1.0), ("b.png", 1, 1.25), ("c.png", 0, 1.5)] {
        picture(&roll.join(name), kind, gain, 0);
    }
    let library = p.join("library");
    let bus = Arc::new(Bus::new());
    let jobs = Jobs::new(bus.clone());
    let options = Options {
        placement: Placement::Copy {
            into: Some(library.clone()),
        },
        ..Options::default()
    };
    let vault = vault();
    let mut lines = Vec::new();
    let report = import::import(
        &vault,
        &jobs,
        std::slice::from_ref(&roll),
        &options,
        1000,
        &mut |l: &Value| {
            lines.push(l.clone());
            if lines.len() == 1 {
                // The jobs centre's Cancel, once the first file is in.
                let started = bus
                    .since(0)
                    .into_iter()
                    .find(|e| e.kind == "helios.job.started")
                    .expect("the import started");
                jobs.cancel(started.payload["id"].as_str().unwrap())
                    .unwrap();
            }
        },
    )
    .unwrap();
    assert!(report.cancelled, "{report:?}");
    assert_eq!((report.files, report.added, report.copied), (1, 1, 1));
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(vault.images().unwrap().len(), 1);

    // Copies only of what was imported, and no part left anywhere.
    let mut copies = Vec::new();
    let mut dirs = vec![library.clone()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else {
                copies.push(path.file_name().unwrap().to_string_lossy().into_owned());
            }
        }
    }
    assert_eq!(copies, ["a.png"], "no half-written copy");

    // egui-pop's jobs model reads typed job events, as helios-gui's host
    // publishes them (`helios.job.started` is `JobEventKind::Started`).
    let mut model = Model::new();
    for e in bus.since(0) {
        let Some(kind) = e
            .kind
            .strip_prefix(helios_core::legacy_kinds::PREFIX)
            .and_then(|name| JobEventKind::ALL.into_iter().find(|k| k.name() == name))
        else {
            continue;
        };
        model.apply(
            &Incoming::new(e.seq, kind, &e.payload).source(&e.source),
            0.0,
        );
    }
    let all = model.all();
    assert_eq!(all.len(), 1);
    let job = all[0];
    assert_eq!(job.kind, "import");
    assert!(job.title.starts_with("Import "), "{}", job.title);
    assert_eq!(job.state, JobState::Cancelled);
    assert!(
        model
            .log(&job.id)
            .iter()
            .any(|l| l.contains("cancelled after 1 of 3")),
        "{:?}",
        model.log(&job.id)
    );
}

/// A darktable sidecar: exposure at `ev`, then a module Helios does not
/// have (reported as not applied).
fn darktable_sidecar(ev: f64) -> String {
    let layouts = helios_xmp::Layouts::built_in();
    let version = *layouts.versions("exposure").iter().max().unwrap();
    let layout = layouts.get("exposure", version).unwrap();
    let bytes = helios_xmp::encode(layout, &serde_json::json!({ "exposure": ev })).unwrap();
    let hex = bytes
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .concat();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="" xmlns:darktable="http://darktable.sf.net/" darktable:history_end="2">
   <darktable:history>
    <rdf:Seq>
     <rdf:li darktable:num="0" darktable:operation="exposure" darktable:enabled="1" darktable:modversion="{version}" darktable:params="{hex}" darktable:multi_name="" darktable:multi_priority="0"/>
     <rdf:li darktable:num="1" darktable:operation="frobnicate" darktable:enabled="1" darktable:modversion="1" darktable:params="00" darktable:multi_name="" darktable:multi_priority="0"/>
    </rdf:Seq>
   </darktable:history>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#
    )
}

#[test]
fn darktable_edits_come_in_as_versions_with_the_import_when_asked() {
    let p = Place::new("darktable");
    let roll = p.join("roll");
    let (edited, bare) = (roll.join("edited.png"), roll.join("bare.png"));
    picture(&edited, 0, 1.0, 0);
    picture(&bare, 1, 1.0, 0);
    std::fs::write(roll.join("edited.png.xmp"), darktable_sidecar(1.0)).unwrap();
    std::fs::write(roll.join("edited_01.png.xmp"), darktable_sidecar(2.0)).unwrap();
    let vault = vault();
    // Off by default: the files only.
    let (report, lines) = run(
        &vault,
        None,
        std::slice::from_ref(&roll),
        &Options::default(),
    );
    assert_eq!((report.added, report.edits), (2, 0), "{lines:?}");
    assert!(
        lines.iter().all(|l| l.get("darktable").is_none()),
        "{lines:?}"
    );
    let id = ImageId::from_hex(
        lines
            .iter()
            .find(|l| l["path"] == serde_json::json!(edited))
            .unwrap()["id"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert!(vault.versions(&id).unwrap().is_empty());
    // Asked: the base and its duplicate, two versions side by side, each
    // with its report (the module Helios does not have).
    let options = Options {
        darktable: true,
        signals: false,
        ..Options::default()
    };
    let (report, lines) = run(&vault, None, std::slice::from_ref(&roll), &options);
    assert_eq!(
        (
            report.unchanged,
            report.edits,
            report.edits_reported,
            report.edits_failed
        ),
        (2, 2, 2, 0),
        "{lines:?}"
    );
    let line = lines
        .iter()
        .find(|l| l["path"] == serde_json::json!(edited))
        .unwrap();
    let kept = line["darktable"].as_array().unwrap();
    assert_eq!(kept.len(), 2, "{line}");
    assert!(kept.iter().all(|k| k["warning"].is_string()), "{line}");
    let mut labels: Vec<String> = vault
        .versions(&id)
        .unwrap()
        .into_iter()
        .map(|v| v.label.unwrap_or_default())
        .collect();
    labels.sort();
    assert_eq!(labels, ["import:xmp", "import:xmp duplicate 01"]);
    // A file without sidecars has none to keep.
    let bare_line = lines
        .iter()
        .find(|l| l["path"] == serde_json::json!(bare))
        .unwrap();
    assert!(bare_line.get("darktable").is_none(), "{bare_line}");
    // Again: the same sidecars add nothing.
    let (report, _) = run(&vault, None, std::slice::from_ref(&roll), &options);
    assert_eq!(report.edits, 0);
    assert_eq!(vault.versions(&id).unwrap().len(), 2);
}

/// [`darktable_sidecar`] with a position, as darktable writes it.
fn darktable_sidecar_at(ev: f64, lat: &str, lon: &str, alt: &str) -> String {
    darktable_sidecar(ev).replace(
        r#"darktable:history_end="2">"#,
        &format!(
            r#"darktable:history_end="2" xmlns:exif="http://ns.adobe.com/exif/1.0/" exif:GPSVersionID="2.2.0.0" exif:GPSLatitude="{lat}" exif:GPSLongitude="{lon}" exif:GPSAltitudeRef="0" exif:GPSAltitude="{alt}">"#
        ),
    )
}

#[test]
fn a_darktable_sidecar_s_position_fills_only_an_image_without_one() {
    use helios_vault::capture::Position;
    use helios_vault::fields::Command;
    use serde_json::json;

    let p = Place::new("darktable-gps");
    let roll = p.join("roll");
    let (placed, far, moved) = (
        roll.join("placed.png"),
        roll.join("far.png"),
        roll.join("moved.png"),
    );
    picture(&placed, 0, 1.0, 0);
    picture(&far, 1, 1.0, 0);
    picture(&moved, 0, 0.5, 0);
    let lyon = darktable_sidecar_at(1.0, "45,45.840000N", "4,50.142000E", "1700/10");
    std::fs::write(roll.join("placed.png.xmp"), &lyon).unwrap();
    std::fs::write(roll.join("moved.png.xmp"), &lyon).unwrap();
    // A latitude out of range is refused.
    std::fs::write(
        roll.join("far.png.xmp"),
        darktable_sidecar_at(1.0, "95,0.000000N", "4,50.142000E", "0/10"),
    )
    .unwrap();
    let vault = vault();
    // moved.png is in the library first, its position set by the user.
    let (_, lines) = run(
        &vault,
        None,
        std::slice::from_ref(&moved),
        &Options::default(),
    );
    let id = |l: &Value| ImageId::from_hex(l["id"].as_str().unwrap()).unwrap();
    let im = id(&lines[0]);
    vault
        .apply(
            &[
                Command::set(im, "gps_lat", json!(48.8566)),
                Command::set(im, "gps_lon", json!(2.3522)),
            ],
            "user",
            None,
            1,
        )
        .unwrap();
    let options = Options {
        darktable: true,
        signals: false,
        ..Options::default()
    };
    let (_, lines) = run(&vault, None, std::slice::from_ref(&roll), &options);
    let line = |path: &Path| {
        lines
            .iter()
            .find(|l| l["path"] == json!(path))
            .unwrap_or_else(|| panic!("{lines:?}"))
    };
    let (ip, ifar) = (id(line(&placed)), id(line(&far)));
    assert_eq!(id(line(&moved)), im);
    let positions = vault.positions_of(&[ip, ifar, im]).unwrap();
    let close = |p: &Option<Position>, lat: f64, lon: f64| {
        p.is_some_and(|p| (p.lat - lat).abs() < 1e-9 && (p.lon - lon).abs() < 1e-9)
    };
    assert!(close(&positions[0], 45.764, 4.8357), "{positions:?}");
    assert_eq!(positions[0].and_then(|p| p.alt), Some(170.0));
    assert_eq!(
        line(&placed)["darktable"][0]["vault"]["gps_set"],
        json!(true)
    );
    assert_eq!(positions[1], None, "out of range: {positions:?}");
    // The user's position stays.
    assert!(close(&positions[2], 48.8566, 2.3522), "{positions:?}");
    assert_eq!(
        line(&moved)["darktable"][0]["vault"]["gps_set"],
        json!(false)
    );
}

#[test]
fn files_an_importer_listed_take_its_values_without_overwriting_the_library() {
    use helios_library::import::{Listed, Metadata};
    use helios_vault::capture::Position;
    use helios_vault::fields::Command;
    use serde_json::json;

    let place = Place::new("listed");
    let (a, b) = (place.join("a.png"), place.join("b.png"));
    picture(&a, 0, 1.0, 0);
    picture(&b, 1, 1.0, 0);
    let vault = vault();
    let listed = |rating: u8| Listed {
        by: "importer:org.example/test".into(),
        files: [
            (
                a.clone(),
                Metadata {
                    rating: Some(rating),
                    labels: vec!["red".into()],
                    tags: vec!["trip".into()],
                    title: Some("Low tide".into()),
                    gps: Some(Position {
                        lat: 45.764,
                        lon: 4.8357,
                        alt: Some(170.0),
                    }),
                    ..Metadata::default()
                },
            ),
            (
                b.clone(),
                Metadata {
                    rejected: Some(true),
                    // out of range: refused, never written
                    gps: Some(Position {
                        lat: 95.0,
                        lon: 4.8,
                        alt: None,
                    }),
                    ..Metadata::default()
                },
            ),
        ]
        .into(),
        synonyms: [("trip".to_string(), vec!["voyage".to_string()])].into(),
    };
    let options = Options {
        signals: false,
        listed: Some(listed(4)),
        ..Options::default()
    };
    let (report, lines) = run(&vault, None, &[a.clone(), b.clone()], &options);
    assert_eq!((report.added, report.metadata), (2, 2), "{lines:?}");
    let id = |l: &Value| ImageId::from_hex(l["id"].as_str().unwrap()).unwrap();
    let (ia, ib) = (id(&lines[0]), id(&lines[1]));
    let fields = vault
        .fields_of(
            &[ia, ib],
            &["rating", "rejected", "labels", "tags", "title"],
        )
        .unwrap();
    assert_eq!(fields[0]["rating"], json!(4));
    assert_eq!(fields[0]["labels"], json!(["red"]));
    assert_eq!(fields[0]["tags"], json!(["trip"]));
    assert_eq!(fields[0]["title"], json!("Low tide"));
    assert_eq!(fields[1]["rejected"], json!(true));
    assert!(fields[1].get("rating").is_none_or(Value::is_null));
    // The position, in range only.
    let positions = vault.positions_of(&[ia, ib]).unwrap();
    assert_eq!(
        positions[0],
        Some(Position {
            lat: 45.764,
            lon: 4.8357,
            alt: Some(170.0)
        })
    );
    assert_eq!(positions[1], None, "{lines:?}");
    assert_eq!(lines[1]["gps"]["set"], json!(false), "{lines:?}");
    // Written under the importer's name.
    let audit = vault.audit(&ia).unwrap();
    assert!(audit.iter().all(|e| e.who == "importer:org.example/test"));
    // The user's own rating and labels stay: a second import only adds.
    vault
        .apply(&[Command::set(ia, "rating", json!(1))], "user", None, 1)
        .unwrap();
    let moved = Position {
        lat: 48.8566,
        lon: 2.3522,
        alt: None,
    };
    vault
        .apply(
            &[
                Command::set(ia, "gps_lat", json!(moved.lat)),
                Command::set(ia, "gps_lon", json!(moved.lon)),
                Command::clear(ia, "gps_alt"),
            ],
            "user",
            None,
            1,
        )
        .unwrap();
    let mut again = listed(5);
    again.files.get_mut(&a).unwrap().labels = vec!["blue".into()];
    let options = Options {
        listed: Some(again),
        ..options
    };
    let (report, lines) = run(&vault, None, std::slice::from_ref(&a), &options);
    assert_eq!(report.unchanged, 1, "{lines:?}");
    let fields = vault.fields_of(&[ia], &["rating", "labels"]).unwrap();
    assert_eq!(fields[0]["rating"], json!(1));
    assert_eq!(fields[0]["labels"], json!(["blue", "red"]));
    // The keywords' synonyms: added once, a second import adds none.
    assert_eq!(
        vault.keyword_synonyms().unwrap(),
        [("trip".to_string(), vec!["voyage".to_string()])].into()
    );
    assert!(
        report
            .changes
            .documents
            .iter()
            .all(|d| d.ns != helios_vault::keywords::SYNONYMS_NS),
        "{:?}",
        report.changes.documents
    );
    // The position the user moved stays too.
    assert_eq!(vault.positions_of(&[ia]).unwrap()[0], Some(moved));
}

/// A batch export planned over library images: each image's copy as the
/// caller's locate names it (the node's photo-access layer), its head
/// version, names from the import's renaming fields with the format's
/// extension, a name taken on disk numbered, an image the layer cannot
/// read refused in the request with its reason.
#[test]
fn an_export_is_planned_with_each_image_s_head_and_its_name() {
    use helios_export::batch::{Clash, Settings};
    use helios_export::{Format, Output};
    use helios_library::export::Source;
    use helios_vault::EditSession;

    let place = Place::new("export-plan");
    let (a, b) = (place.join("in/IMG_0001.png"), place.join("in/IMG_0002.png"));
    picture(&a, 0, 1.0, 0);
    picture(&b, 1, 1.0, 1);
    let v = vault();
    let ia = v.import_file(&a, 10).unwrap();
    let ib = v.import_file(&b, 10).unwrap();
    // `a` was edited: its head goes in the request.
    let (mut session, _) = EditSession::open(&v, ia).unwrap();
    let saved = session
        .save(
            &v,
            serde_json::json!({ "nodes": {} }),
            "exposure",
            "user",
            11,
        )
        .unwrap()
        .expect("a version");
    let out = place.join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("IMG_0001-x.jpg"), b"taken").unwrap();
    let missing = ImageId::from_hex(&"ee".repeat(32)).unwrap();
    let settings = Settings {
        output: Output::from(Format::Jpeg { quality: 90 }),
        folder: out.clone(),
        pattern: "{stem}-x".into(),
        clash: Clash::Number,
    };
    // Here, `b` on the node `cloudy`; `missing` nowhere.
    let (fa, fb) = (a.clone(), b.clone());
    let locate = move |id: &ImageId| {
        if *id == ia {
            Ok(Source {
                copy: fa.clone(),
                from: None,
            })
        } else if *id == ib {
            Ok(Source {
                copy: fb.clone(),
                from: Some("cloudy".into()),
            })
        } else {
            Err("No copy of the photo is known".to_string())
        }
    };
    let request = helios_library::export::plan(
        &v,
        &[ia, ib, missing],
        settings,
        Some("exposure".into()),
        &locate,
    )
    .unwrap();
    assert_eq!(request.node.as_deref(), Some("exposure"));
    let items = &request.items;
    assert_eq!(items.len(), 3);
    assert_eq!(items[0].source, a);
    assert_eq!(items[0].version, Some(saved.id.hex()));
    assert_eq!(items[0].output, out.join("IMG_0001-x-2.jpg"), "numbered");
    assert_eq!(items[0].from, None, "at hand");
    assert_eq!(items[1].version, None, "never edited");
    assert_eq!(items[1].output, out.join("IMG_0002-x.jpg"));
    assert_eq!(items[1].from.as_deref(), Some("cloudy"), "fetched");
    assert_eq!(
        items[2].error.as_deref(),
        Some("No copy of the photo is known"),
        "the layer's reason"
    );
    // `{seq}` is the image's place in the batch; a bad pattern is refused.
    let numbered = Settings {
        output: Output::from(Format::Png { bits: 8 }),
        folder: out.clone(),
        pattern: "trip-{seq:3}".into(),
        clash: Clash::Number,
    };
    let request = helios_library::export::plan(&v, &[ib, ia], numbered, None, &locate).unwrap();
    assert_eq!(request.items[0].output, out.join("trip-001.png"));
    assert_eq!(request.items[1].output, out.join("trip-002.png"));
    let bad = Settings {
        output: Output::from(Format::Tiff),
        folder: out,
        pattern: "{nope}".into(),
        clash: Clash::Number,
    };
    assert!(helios_library::export::plan(&v, &[ia], bad, None, &locate).is_err());
}

/// Waits up to `seconds` for an event `kind` on `bus`: its payload.
fn event(bus: &Bus, kind: &str, seconds: u64) -> Option<Value> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
    while std::time::Instant::now() < deadline {
        if let Some(e) = bus.since(0).into_iter().find(|e| e.kind == kind) {
            return Some(e.payload.clone());
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    None
}

/// A card taken out mid-import pauses the job, saying to reinsert it;
/// put back, the import goes on and every file comes in.
#[test]
fn a_card_taken_out_pauses_the_import_until_it_is_back() {
    let p = Place::new("lost-card");
    let card = p.join("EOS_DIGITAL");
    let away = p.join("away");
    for (name, kind, gain) in [("a.png", 0, 1.0), ("b.png", 1, 1.25), ("c.png", 0, 1.5)] {
        picture(&card.join("DCIM/100CANON").join(name), kind, gain, 0);
    }
    let bus = Arc::new(Bus::new());
    let jobs = Jobs::new(bus.clone());
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let options = Options {
        placement: Placement::Copy {
            into: Some(p.join("library")),
        },
        cancel: Some(cancel.clone()),
        ..Options::default()
    };
    let vault = vault();
    let (report, paused) = std::thread::scope(|scope| {
        let importing = scope.spawn(|| {
            let mut lines = 0;
            import::import(
                &vault,
                &jobs,
                std::slice::from_ref(&card),
                &options,
                1000,
                &mut |_: &Value| {
                    lines += 1;
                    if lines == 1 {
                        // Taken out after its first file.
                        std::fs::rename(&card, &away).unwrap();
                    }
                },
            )
        });
        let paused = event(&bus, "helios.job.paused", 30);
        if paused.is_some() {
            std::fs::rename(&away, &card).unwrap();
        }
        if paused.is_none() || event(&bus, "helios.job.finished", 30).is_none() {
            // Never hang: a job that did not pause or end is stopped.
            cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        (importing.join().unwrap(), paused)
    });
    let paused = paused.expect("the import paused");
    assert_eq!(paused["reason"], "Reinsert EOS_DIGITAL to go on");
    let report = report.unwrap();
    assert!(!report.cancelled, "{report:?}");
    assert_eq!((report.added, report.failed), (3, 0), "{report:?}");
    let kinds: Vec<&str> = bus
        .since(0)
        .iter()
        .map(|e| e.kind)
        .filter(|k| {
            [
                "helios.job.paused",
                "helios.job.resumed",
                "helios.job.finished",
            ]
            .contains(k)
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "helios.job.paused",
            "helios.job.resumed",
            "helios.job.finished"
        ]
    );
}

/// A paused import can still be cancelled.
#[test]
fn a_paused_import_can_be_cancelled() {
    let p = Place::new("lost-cancel");
    let card = p.join("EOS_DIGITAL");
    for (name, kind) in [("a.png", 0), ("b.png", 1)] {
        picture(&card.join("DCIM").join(name), kind, 1.0, 0);
    }
    let bus = Arc::new(Bus::new());
    let jobs = Jobs::new(bus.clone());
    let options = Options::default();
    let vault = vault();
    let report = std::thread::scope(|scope| {
        let importing = scope.spawn(|| {
            import::import(
                &vault,
                &jobs,
                std::slice::from_ref(&card),
                &options,
                1000,
                &mut |_: &Value| {
                    let _ = std::fs::remove_dir_all(card.join("DCIM"));
                },
            )
        });
        let started = event(&bus, "helios.job.started", 30).expect("started");
        let id = started["id"].as_str().unwrap().to_string();
        // Cancelled whether it paused or not: never left waiting.
        let paused = event(&bus, "helios.job.paused", 30);
        jobs.cancel(&id).unwrap();
        (importing.join().unwrap(), paused)
    });
    let (report, paused) = report;
    assert!(paused.is_some(), "the import paused");
    let report = report.unwrap();
    assert!(report.cancelled, "{report:?}");
    assert_eq!(report.added, 1);
    assert!(event(&bus, "helios.job.cancelled", 1).is_some());
}

/// After a copy, a card is safe to format only when every photo on it has
/// a copy in the library folder, by content: a duplicate of a referenced
/// file left out keeps it unsafe.
#[test]
fn a_card_is_safe_to_format_once_every_photo_is_copied() {
    let p = Place::new("format");
    let card = p.join("EOS_DIGITAL");
    let dcim = card.join("DCIM/100CANON");
    picture(&dcim.join("a.png"), 0, 1.0, 0);
    picture(&dcim.join("b.png"), 1, 1.25, 0);
    // b is in the library already, referenced where it is.
    let elsewhere = p.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::copy(dcim.join("b.png"), elsewhere.join("b.png")).unwrap();
    let vault = vault();
    run(&vault, None, &[elsewhere], &Options::default());
    let copy = |duplicates| Options {
        placement: Placement::Copy {
            into: Some(p.join("library")),
        },
        duplicates,
        ..Options::default()
    };
    let bus = Arc::new(Bus::new());
    let (report, lines) = run(
        &vault,
        Some(bus.clone()),
        std::slice::from_ref(&card),
        &copy(Duplicates::Skip),
    );
    assert_eq!((report.added, report.skipped), (1, 1), "{lines:?}");
    let [first] = report.cards.as_slice() else {
        panic!("one card: {report:?}");
    };
    assert_eq!(
        (first.label.as_str(), first.photos, first.missing),
        ("EOS_DIGITAL", 2, 1)
    );
    assert!(!first.safe_to_format);
    assert!(
        bus.since(0).iter().any(|e| e.kind == "helios.job.log"
            && e.payload["text"] == "EOS_DIGITAL: 1 photo not in the Library"),
        "the job says it"
    );
    // Copied too, b makes the card safe; a folder is never a card.
    let (report, _) = run(
        &vault,
        None,
        std::slice::from_ref(&card),
        &copy(Duplicates::Keep),
    );
    assert_eq!(report.cards.len(), 1);
    assert!(report.cards[0].safe_to_format, "{report:?}");
    assert_eq!(
        report.cards[0].said(),
        "EOS_DIGITAL: safe to format (1 copy, in the Library: no backup set up)"
    );
    let (report, _) = run(&vault, None, &[dcim], &copy(Duplicates::Skip));
    assert!(report.cards.is_empty());
}

#[test]
fn an_import_is_undone_and_redone_its_files_kept() {
    let p = Place::new("undo");
    let roll = p.join("roll");
    let (edited, bare) = (roll.join("edited.png"), roll.join("bare.png"));
    picture(&edited, 0, 1.0, 0);
    picture(&bare, 1, 1.0, 0);
    std::fs::write(roll.join("edited.png.xmp"), darktable_sidecar(1.0)).unwrap();
    let library = p.join("library");
    let vault = vault();
    // One image the library had before: its rows come back as they were.
    let (first, _) = run(
        &vault,
        None,
        std::slice::from_ref(&bare),
        &Options::default(),
    );
    assert_eq!(first.added, 1);
    let options = Options {
        placement: Placement::Copy {
            into: Some(library.clone()),
        },
        duplicates: Duplicates::Keep,
        darktable: true,
        ..Options::default()
    };
    let before: Vec<_> = vault.images().unwrap();
    let (report, lines) = run(&vault, None, std::slice::from_ref(&roll), &options);
    assert_eq!(
        (report.added, report.located, report.edits),
        (1, 1, 1),
        "{lines:?}"
    );
    // The copy of the image the library had is a sighting, a fact: not a
    // change an undo takes back.
    assert_eq!(report.changes.images.len(), 1, "{:?}", report.changes);
    assert_eq!(report.changes.added(), 1);
    assert!(!report.copies.is_empty());
    let after: Vec<_> = vault
        .images()
        .unwrap()
        .iter()
        .map(|i| vault.rows(&i.id).unwrap())
        .collect();
    let mut files: Vec<PathBuf> = report.copies.clone();
    files.extend([edited.clone(), bare.clone(), roll.join("edited.png.xmp")]);

    // Undo: the new image leaves the Library, what Helios saw stays (the
    // image, its sightings), and so do the files.
    let undone = vault.revert(&report.changes).unwrap();
    assert_eq!((undone.removed, undone.changed, undone.kept), (0, 1, 0));
    assert_eq!(vault.images().unwrap(), before);
    let bare_id = before[0].id;
    assert_eq!(
        vault.locations(&bare_id).unwrap().len(),
        2,
        "the copy's sighting stays"
    );
    let new_id = report.changes.images[0].image;
    assert!(!vault.in_library(&new_id).unwrap());
    assert!(vault.image(&new_id).unwrap().is_some(), "still known");
    assert!(!vault.sightings(&new_id).unwrap().is_empty());
    assert!(
        vault.versions(&new_id).unwrap().is_empty(),
        "its edit taken back"
    );
    for f in &files {
        assert!(f.is_file(), "{} stays on disk", f.display());
    }

    // Redo: everything back, versions and signals included.
    vault.replay(&report.changes).unwrap();
    let redone: Vec<_> = vault
        .images()
        .unwrap()
        .iter()
        .map(|i| vault.rows(&i.id).unwrap())
        .collect();
    assert_eq!(redone, after);

    // Undo again: the same import later finds its copies still in the
    // library folder, by their hash, and copies nothing again.
    vault.revert(&report.changes).unwrap();
    assert_eq!(vault.images().unwrap(), before);
    let (again, lines) = run(&vault, None, std::slice::from_ref(&roll), &options);
    assert_eq!((again.added, again.copied), (1, 0), "{lines:?}");
    for f in &files {
        assert!(f.is_file(), "{} stays on disk", f.display());
    }
}

/// The modification time of `path`, in seconds, as a listing records it.
fn modified_of(path: &Path) -> u64 {
    std::fs::metadata(path)
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// Records what the import window's scan and the map job know of the file
/// at `path`: a sighting with its image (the map job confirmed it).
fn seen_as(vault: &Vault<MemoryStore>, path: &Path, id: ImageId) {
    let size = std::fs::metadata(path).unwrap().len();
    let mut s =
        helios_vault::Sighting::seen(path.to_path_buf(), size, modified_of(path), 900, "import");
    s.image = Some(id);
    s.partial = Some(vault.image(&id).unwrap().unwrap().partial);
    vault.record_sighting(&s).unwrap();
}

/// Overwrites the file at `path` with other bytes of the same size,
/// keeping its modification time: a read of it would see another content,
/// so a file read shows (a reader that tells on itself).
fn tamper(path: &Path) {
    let meta = std::fs::metadata(path).unwrap();
    let modified = meta.modified().unwrap();
    std::fs::write(path, vec![0x5au8; meta.len() as usize]).unwrap();
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
}

#[test]
fn an_import_of_files_seen_before_sets_the_flag_without_reading_them() {
    let p = Place::new("flag-seen");
    let (first, again) = (p.join("roll/a.png"), p.join("roll2/a.png"));
    picture(&first, 0, 1.0, 0);
    std::fs::create_dir_all(again.parent().unwrap()).unwrap();
    std::fs::copy(&first, &again).unwrap();
    let vault = vault();
    // Imported once, then taken out of the Library: known, off it.
    let (report, _) = run(&vault, None, &[p.join("roll")], &Options::default());
    let id = report.changes.images[0].image;
    vault.set_in_library(&[id], false, "user", 1100).unwrap();
    assert!(vault.images().unwrap().is_empty());
    // The scan listed its copy in roll2, the map job confirmed it.
    seen_as(&vault, &again, id);
    tamper(&again);
    let reads = vault.reads();
    let (report, lines) = run(&vault, None, &[p.join("roll2")], &Options::default());
    assert_eq!(report.added, 1, "{lines:?}");
    assert_eq!(report.read, 0, "nothing read: {lines:?}");
    assert_eq!(
        (vault.reads().full_hashes, vault.reads().partial_hashes),
        (reads.full_hashes, reads.partial_hashes)
    );
    // Flagged by the lookup: had the file been read, its other bytes
    // would be another image.
    let flag = vault.library_flag(&id).unwrap().unwrap();
    assert!(flag.in_library);
    assert_eq!(flag.at, Some(1000));
    assert!(
        flag.by.as_deref().is_some_and(|b| b.starts_with("import-")),
        "{flag:?}"
    );
    assert_eq!(vault.images().unwrap().len(), 1);

    // Undo clears the flag and keeps the sightings and the files; redo sets
    // it again.
    let undone = vault.revert(&report.changes).unwrap();
    assert_eq!(undone.changed, 1);
    assert!(!vault.in_library(&id).unwrap());
    assert_eq!(vault.sightings(&id).unwrap().len(), 2);
    assert!(first.is_file() && again.is_file());
    vault.replay(&report.changes).unwrap();
    assert!(vault.in_library(&id).unwrap());
    assert_eq!(vault.sightings(&id).unwrap().len(), 2);
}

#[test]
fn a_copy_records_a_sighting_where_it_lands_and_an_add_in_place_none() {
    let p = Place::new("flag-places");
    let (here, there) = (p.join("disk/a.png"), p.join("card/DCIM/100/b.png"));
    picture(&here, 0, 1.0, 0);
    picture(&there, 1, 1.0, 0);
    let library = p.join("library");
    let vault = vault();
    // Added where it is: zero copies, its one sighting at its place.
    let (added, _) = run(&vault, None, &[p.join("disk")], &Options::default());
    assert_eq!((added.added, added.copied), (1, 0));
    let a = added.changes.images[0].image;
    let sightings = vault.sightings(&a).unwrap();
    assert_eq!(sightings.len(), 1);
    assert_eq!(sightings[0].path, here);
    assert!(!library.exists(), "nothing copied");
    // Copied into the Library: one copy, a sighting where it landed, seen
    // by the import and verified; the card's file, read whole while
    // copied, is a sighting too.
    let options = Options {
        placement: Placement::Copy {
            into: Some(library.clone()),
        },
        ..Options::default()
    };
    let (copied, _) = run(&vault, None, &[p.join("card")], &options);
    assert_eq!((copied.added, copied.copied), (1, 1));
    let b = copied.changes.images[0].image;
    let sightings = vault.sightings(&b).unwrap();
    assert_eq!(sightings.len(), 2, "{sightings:?}");
    let landed = sightings
        .iter()
        .find(|s| s.path.starts_with(&library))
        .expect("a sighting in the library folder");
    assert_eq!(landed.seen_by, "import");
    assert!(landed.last_verified.is_some());
    assert!(sightings.iter().any(|s| s.path == there), "{sightings:?}");
    assert!(vault.in_library(&a).unwrap() && vault.in_library(&b).unwrap());
}

#[test]
fn a_copy_import_run_again_reads_none_of_what_it_copied() {
    let p = Place::new("copy-again");
    let card = p.join("card").join("DCIM").join("100");
    let (a, b) = (card.join("a.png"), card.join("b.png"));
    picture(&a, 0, 1.0, 0);
    picture(&b, 1, 1.0, 0);
    let vault = vault();
    let options = Options {
        placement: Placement::Copy {
            into: Some(p.join("library")),
        },
        ..Options::default()
    };
    let sources = [p.join("card")];
    let (first, lines) = run(&vault, None, &sources, &options);
    assert_eq!((first.added, first.copied), (2, 2), "{lines:?}");
    assert!(first.read > 0);

    // Run again (a resumed card, say): each file is known by its place,
    // size and time, left out as already in the Library, nothing read.
    // `a` now holds other bytes of the same size and time: a read would
    // see another image.
    tamper(&a);
    let reads = vault.reads();
    let (again, lines) = run(&vault, None, &sources, &options);
    assert_eq!(
        (again.skipped, again.added, again.copied, again.read),
        (2, 0, 0, 0),
        "{lines:?}"
    );
    assert_eq!(
        (vault.reads().full_hashes, vault.reads().partial_hashes),
        (reads.full_hashes, reads.partial_hashes)
    );
    assert_eq!(vault.images().unwrap().len(), 2);

    // A file changed since (another time) is read and copied again.
    picture(&b, 1, 0.5, 3);
    std::fs::File::options()
        .write(true)
        .open(&b)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(2_000_000_000))
        .unwrap();
    let (changed, lines) = run(&vault, None, &sources, &options);
    assert_eq!(
        (changed.added, changed.copied, changed.skipped),
        (1, 1, 1),
        "{lines:?}"
    );
    assert_eq!(status_of(&lines, &b), "added");
    assert!(changed.read > 0);
    let held: Vec<ImageId> = first.changes.images.iter().map(|c| c.image).collect();
    let new_b = changed
        .changes
        .images
        .iter()
        .map(|c| c.image)
        .find(|id| !held.contains(id))
        .expect("the changed file is a new image");

    // An image taken out of the Library is imported again, as an import in
    // place does: its file is read and copied anew.
    vault.set_in_library(&[new_b], false, "user", 1100).unwrap();
    let (back, lines) = run(&vault, None, &sources, &options);
    assert_eq!((back.added, back.skipped), (1, 1), "{lines:?}");
    assert_eq!(status_of(&lines, &b), "added");
    assert!(back.read > 0);
    assert!(vault.in_library(&new_b).unwrap());
}

#[test]
fn a_duplicate_of_the_library_is_found_by_a_lookup_not_a_read() {
    let p = Place::new("flag-duplicate");
    let (kept, copy) = (p.join("library/a.png"), p.join("roll/a-copy.png"));
    picture(&kept, 0, 1.0, 0);
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    std::fs::copy(&kept, &copy).unwrap();
    let vault = vault();
    let (report, _) = run(&vault, None, &[p.join("library")], &Options::default());
    let id = report.changes.images[0].image;
    seen_as(&vault, &copy, id);
    tamper(&copy);
    let (report, lines) = run(&vault, None, &[p.join("roll")], &Options::default());
    // The map knows it holds a Library image: already in the Library, at
    // that place, nothing read and nothing added.
    assert_eq!(
        (report.unchanged, report.added, report.read),
        (1, 0, 0),
        "{lines:?}"
    );
    assert_eq!(vault.images().unwrap().len(), 1);
    // An image only seen, off the Library, is no duplicate: it is imported.
    vault.set_in_library(&[id], false, "user", 1100).unwrap();
    let (report, lines) = run(&vault, None, &[p.join("roll")], &Options::default());
    assert_eq!((report.added, report.skipped), (1, 0), "{lines:?}");
}

/// A cull measurer noting the files it reads.
struct Noting(std::sync::Mutex<Vec<PathBuf>>);

impl helios_library::cull::Measurer for Noting {
    fn measure(&self, path: &Path) -> Result<Signals, String> {
        self.0.lock().unwrap().push(path.to_path_buf());
        Ok(Signals::default())
    }
}

/// A photo copied from a card into the Library, in a vault of its own:
/// the card's file, the library copy, and the vault knowing both.
fn copied_from_a_card(name: &str) -> (Place, Vault<MemoryStore>, ImageId, PathBuf, PathBuf) {
    let p = Place::new(name);
    let card = p.join("card/DCIM/100");
    let on_card = card.join("IMG_0001.png");
    picture(&on_card, 0, 1.0, 0);
    let vault = vault();
    let options = Options {
        placement: Placement::Copy {
            into: Some(p.join("library")),
        },
        ..Options::default()
    };
    let (report, lines) = run(&vault, None, &[p.join("card")], &options);
    assert_eq!((report.added, report.copied), (1, 1), "{lines:?}");
    let id = report.changes.images[0].image;
    let at: Vec<PathBuf> = vault
        .locations(&id)
        .unwrap()
        .into_iter()
        .map(|l| l.path)
        .collect();
    assert_eq!(at.len(), 2, "the copy and the card's file: {at:?}");
    // Measured by the import: forgotten, for the cull backfill to measure.
    vault.set_signals(&id, None).unwrap();
    let copy = at
        .iter()
        .find(|a| a.starts_with(p.join("library")))
        .expect("a library copy")
        .clone();
    (p, vault, id, std::path::absolute(&on_card).unwrap(), copy)
}

/// The batch item exporting `id` into `out`, its copy named `a.png`.
fn export_source(
    vault: &Vault<MemoryStore>,
    id: ImageId,
    out: &Path,
) -> helios_export::batch::Item {
    use helios_export::batch::{Clash, Settings};
    use helios_export::{Format, Output};
    use helios_library::export::Source;
    let settings = Settings {
        output: Output::from(Format::Jpeg { quality: 90 }),
        folder: out.to_path_buf(),
        pattern: "{stem}".into(),
        clash: Clash::Number,
    };
    let locate = |_: &ImageId| {
        Ok(Source {
            copy: PathBuf::from("a.png"),
            from: None,
        })
    };
    helios_library::export::plan(vault, &[id], settings, None, &locate)
        .unwrap()
        .items
        .remove(0)
}

/// The copy the read order picks to read, as the node's photo-access
/// layer's local drivers rank them (its own tests read through it).
#[expect(
    clippy::disallowed_methods,
    reason = "this test checks the read order the photo-access layer's local drivers stand on: which copy of a card import is read"
)]
fn to_read(vault: &Vault<MemoryStore>, id: &ImageId) -> Result<Option<PathBuf>, String> {
    Ok(vault.file_to_read(id)?.map(|l| l.path))
}

fn culled(vault: &Vault<MemoryStore>) -> (helios_library::cull::Backfill, Vec<PathBuf>) {
    let measurer = Noting(std::sync::Mutex::default());
    // Stands in for the node's photo-access layer, whose local drivers
    // rank the copies by the same read order (its own tests read cull
    // through it).
    let original = |id: &ImageId| to_read(vault, id)?.ok_or_else(|| "no copy at hand".to_string());
    let done = helios_library::cull::backfill_by(
        vault,
        &Jobs::new(Arc::default()),
        &measurer,
        &original,
        None,
        8,
    )
    .unwrap();
    (done, measurer.0.into_inner().unwrap())
}

/// An image copied from a card has two locations, the library copy and
/// the card's file: cull and a library view read the library copy, the
/// card plugged in or not; without the library copy, the card's file;
/// without either, the image is said missing. (Export asks the node's
/// photo-access layer, whose local drivers rank copies by the same read
/// order: its own tests.)
#[test]
fn an_image_copied_from_a_card_is_read_from_its_library_copy() {
    let (_p, vault, id, on_card, copy) = copied_from_a_card("read-library-copy");
    assert!(on_card.is_file() && copy.is_file());

    // Both at hand: the library copy, for cull and a view.
    assert_eq!(to_read(&vault, &id).unwrap().unwrap(), copy);
    let (done, read) = culled(&vault);
    assert_eq!((done.measured, read), (1, vec![copy.clone()]));
    let rows = vault.library_rows(&[id], &[]).unwrap();
    let first = rows[0].locations.iter().find(|l| l.present()).unwrap();
    assert_eq!(first.path, copy, "a view's first present copy");

    // The library copy gone: the card's file.
    std::fs::remove_file(&copy).unwrap();
    assert_eq!(to_read(&vault, &id).unwrap().unwrap(), on_card);

    // Neither: none to read.
    std::fs::remove_file(&on_card).unwrap();
    assert_eq!(to_read(&vault, &id).unwrap(), None);
}

/// A photo turned in the library is exported turned: its batch item
/// carries the library's quarter turns, gone once turned back.
#[test]
fn a_turned_image_is_exported_with_its_turns() {
    use helios_vault::rotation::Turn;
    let (p, vault, id, _, _) = copied_from_a_card("export-turned");
    let out = p.join("out");
    assert_eq!(export_source(&vault, id, &out).turns, 0);
    vault.rotate(&[id], Turn::Right, "test", 1).unwrap();
    assert_eq!(export_source(&vault, id, &out).turns, 1);
    vault.rotate(&[id], Turn::Right, "test", 2).unwrap();
    assert_eq!(export_source(&vault, id, &out).turns, 2);
    vault.rotate(&[id], Turn::Reset, "test", 3).unwrap();
    assert_eq!(export_source(&vault, id, &out).turns, 0);
}

/// Cull without the library copy measures the card's file, and with
/// neither counts the photo missing.
#[test]
fn cull_falls_back_to_the_card_then_says_missing() {
    let (_p, vault, _, on_card, copy) = copied_from_a_card("cull-card-fallback");
    std::fs::remove_file(&copy).unwrap();
    let (done, read) = culled(&vault);
    assert_eq!((done.measured, read), (1, vec![on_card]));

    let (_p, vault, _, on_card, copy) = copied_from_a_card("cull-none-at-hand");
    std::fs::remove_file(&copy).unwrap();
    std::fs::remove_file(&on_card).unwrap();
    let (done, read) = culled(&vault);
    assert_eq!((done.measured, done.missing, read.len()), (0, 1, 0));
}

/// A card's volume mounted at `root`, known by its filesystem's UUID.
fn card_at(root: &Path, uuid: &str) -> helios_storage::Volume {
    let mut v = helios_storage::Card {
        label: "EOS_DIGITAL".into(),
        root: root.to_path_buf(),
        capacity: Some(64_000_000_000),
    }
    .volume();
    v.id = helios_storage::VolumeId(format!("uuid:{uuid}"));
    v.identified_by = helios_storage::Identity::Uuid;
    v
}

#[test]
fn a_card_copied_once_is_known_wherever_it_is_mounted_and_another_card_is_not() {
    let p = Place::new("card-volume");
    let (first, second) = (p.join("media/EOS_DIGITAL"), p.join("media/EOS_DIGITAL1"));
    let photo = |root: &Path| root.join("DCIM/100CANON/a.png");
    picture(&photo(&first), 0, 1.0, 0);
    let library = p.join("library");
    let vault = vault();
    let copy = |mounted: helios_storage::Volume| Options {
        placement: Placement::Copy {
            into: Some(library.clone()),
        },
        mounted: Some(vec![mounted]),
        ..Options::default()
    };
    let (report, _) = run(
        &vault,
        None,
        std::slice::from_ref(&first),
        &copy(card_at(&first, "0b1f")),
    );
    assert_eq!(report.copied, 1);
    let id = report.changes.images[0].image;
    // The card's file is known by the card's volume and its path there.
    let s = vault
        .sighting_at(
            Some(&helios_storage::VolumeId("uuid:0b1f".into())),
            Some(Path::new("DCIM/100CANON/a.png")),
            &photo(&first),
        )
        .unwrap()
        .expect("the card's file recorded on its volume");
    assert_eq!(s.image, Some(id));
    // The history keeps the card's volume with its source.
    let history = helios_library::import_history::list(&vault, None).unwrap();
    let place = history[0].place_of(&first).expect("the card's place");
    assert_eq!(place.volume.0, "uuid:0b1f");
    assert_eq!(place.rel_path, PathBuf::new());

    // The same card mounted elsewhere (its folder moved, its time kept):
    // already seen, nothing read.
    std::fs::rename(&first, &second).unwrap();
    tamper(&photo(&second));
    let (report, lines) = run(
        &vault,
        None,
        std::slice::from_ref(&second),
        &copy(card_at(&second, "0b1f")),
    );
    assert_eq!(report.read, 0, "nothing read: {lines:?}");
    assert_eq!((report.copied, report.added), (0, 0), "{lines:?}");
    // Recorded where it is now: one sighting of it on the card.
    let on_card: Vec<_> = vault
        .sightings(&id)
        .unwrap()
        .into_iter()
        .filter(|s| s.volume.is_some())
        .collect();
    assert_eq!(on_card.len(), 1, "{on_card:?}");
    assert_eq!(on_card[0].path, photo(&second));

    // Another card mounted at that same path, its file alike in size and
    // time: not taken for the first card's, read.
    let (report, lines) = run(
        &vault,
        None,
        std::slice::from_ref(&second),
        &copy(card_at(&second, "aaaa")),
    );
    assert!(report.read > 0, "another card's file is read: {lines:?}");
}

/// An import session (`docs/design/library.md`, the Imports section):
/// each import's record keeps the photos it brought in, and a smart
/// album's `import` rule selects exactly them; the same photos imported
/// again are no new session's.
#[test]
fn an_import_session_keeps_its_photos_and_a_rule_selects_them() {
    use helios_library::import_history;
    use helios_vault::Query;
    use helios_vault::rules::{IMPORT_HISTORY, Rule};
    assert_eq!(format!("library/{}", import_history::NS), IMPORT_HISTORY);
    let p = Place::new("sessions");
    let (first, second) = (p.join("first"), p.join("second"));
    picture(&first.join("a.png"), 0, 1.0, 0);
    picture(&first.join("b.png"), 1, 1.0, 0);
    picture(&second.join("c.png"), 0, 0.5, 3);
    let vault = vault();
    let (one, _) = run(
        &vault,
        None,
        std::slice::from_ref(&first),
        &Options::default(),
    );
    let (two, _) = run(
        &vault,
        None,
        std::slice::from_ref(&second),
        &Options::default(),
    );
    // Imported again: nothing new, an empty session.
    run(
        &vault,
        None,
        std::slice::from_ref(&first),
        &Options::default(),
    );
    let records = import_history::list(&vault, None).unwrap();
    assert_eq!(records.len(), 3);
    assert!(records[0].images.is_empty(), "{:?}", records[0]);
    assert_eq!(records[1].images.len(), 1);
    assert_eq!(records[2].images.len(), 2);
    // The report names its record: the session the Library shows.
    assert_eq!(one.history.as_deref(), Some(records[2].id.as_str()));
    assert_eq!(two.history.as_deref(), Some(records[1].id.as_str()));
    let selected = |id: &str| {
        let rules = Rule::parse(&serde_json::json!({"match": "all", "rules": [
            {"field": "import", "op": "in", "value": id},
        ]}))
        .unwrap();
        let cursor = vault
            .open_cursor(Query {
                rules: Some(rules),
                ..Query::default()
            })
            .unwrap();
        let mut ids: Vec<String> = vault
            .cursor_ids(cursor.id, 0, 99)
            .unwrap()
            .into_iter()
            .map(|i| i.hex())
            .collect();
        vault.close_cursor(cursor.id);
        ids.sort();
        ids
    };
    let mut kept = records[2].images.clone();
    kept.sort();
    assert_eq!(selected(&records[2].id), kept);
    assert_eq!(selected(&records[1].id), records[1].images);
    assert!(selected(&records[0].id).is_empty());
}

/// Two imports of the same card, copied into one library at once (Import
/// pressed twice): each photo is one image with one copy, on either store,
/// and an import run again brings in nothing new and says so.
fn two_imports_at_once<S: helios_vault::Store + Send + 'static>(name: &str, vault: Vault<S>) {
    let p = Place::new(name);
    let card = p.join("card/DCIM/100");
    for i in 0..24u32 {
        picture(
            &card.join(format!("IMG_{i}.png")),
            i % 2,
            1.0 + i as f32 / 10.0,
            i,
        );
    }
    let options = Options {
        placement: Placement::Copy {
            into: Some(p.join("library")),
        },
        ..Options::default()
    };
    let vault = Arc::new(vault);
    let sources = vec![p.join("card")];
    let runs: Vec<_> = (0..2)
        .map(|n| {
            let (vault, sources, options) = (vault.clone(), sources.clone(), options.clone());
            std::thread::spawn(move || {
                let jobs = Jobs::new(Arc::default());
                import::import(&*vault, &jobs, &sources, &options, 1000 + n, &mut |_| {}).unwrap()
            })
        })
        .collect();
    let reports: Vec<import::Report> = runs.into_iter().map(|r| r.join().unwrap()).collect();
    assert_eq!(
        reports.iter().map(|r| r.added).sum::<u64>(),
        24,
        "each photo added once: {reports:?}"
    );
    assert_eq!(vault.images().unwrap().len(), 24);
    let cursor = vault.open_cursor(helios_vault::Query::default()).unwrap();
    let mut listed = vault.cursor_ids(cursor.id, 0, 100).unwrap();
    listed.dedup();
    assert_eq!(
        (cursor.count, listed.len()),
        (24, 24),
        "the Library lists each photo once"
    );
    let mut copies = Vec::new();
    for entry in walk(&p.join("library")) {
        if entry.extension().is_some_and(|e| e == "png") {
            copies.push(entry);
        }
    }
    assert_eq!(copies.len(), 24, "one copy each: {copies:?}");

    // The card imported again: nothing new, each photo said to be in the
    // Library already.
    let jobs = Jobs::new(Arc::default());
    let again = import::import(&*vault, &jobs, &sources, &options, 2000, &mut |_| {}).unwrap();
    assert_eq!((again.added, again.skipped), (0, 24), "{again:?}");
    assert_eq!(vault.images().unwrap().len(), 24);
}

/// Every file under `dir`, the staging folder left out.
fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.file_name().is_some_and(|n| n == ".helios-part") {
            continue;
        }
        if path.is_dir() {
            files.extend(walk(&path));
        } else {
            files.push(path);
        }
    }
    files
}

#[test]
fn two_imports_of_one_card_at_once_make_each_photo_once_in_memory() {
    two_imports_at_once("twice-memory", vault());
}

#[test]
fn two_imports_of_one_card_at_once_make_each_photo_once_in_sqlite() {
    let p = Place::new("twice-sqlite-db");
    let store = helios_vault_sqlite::SqliteStore::open(&p.join("vault.db")).unwrap();
    two_imports_at_once("twice-sqlite", Vault::new(store));
}

/// A card of two RAW+JPEG pairs, a lone raw and a lone JPEG, imported as
/// the import window hands it (each file a source): four photos, each
/// pair one photo with its JPEG as the `camera` file, nothing left for
/// the health check's "Pair RAW+JPEG Files"; undone and redone as one
/// step; imported again, the JPEGs stay their raws' files.
#[test]
fn raw_jpeg_pairs_of_a_card_are_imported_as_one_photo_each() {
    use helios_library::pairs;
    let p = Place::new("pairs");
    let dcim = p.join("card").join("DCIM").join("100HELIO");
    std::fs::create_dir_all(&dcim).unwrap();
    for (name, bytes) in [
        ("IMG_0001.NEF", "raw one"),
        ("IMG_0002.PEF", "raw two"),
        ("IMG_0003.RW2", "raw three"),
    ] {
        std::fs::write(dcim.join(name), bytes).unwrap();
    }
    picture(&dcim.join("IMG_0001.JPG"), 0, 1.0, 0);
    picture(&dcim.join("IMG_0002.JPG"), 1, 1.0, 0);
    picture(&dcim.join("IMG_0004.JPG"), 0, 0.5, 3);
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dcim)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    files.sort();
    let options = Options {
        placement: Placement::Copy {
            into: Some(p.join("library")),
        },
        ..Options::default()
    };
    let vault = vault();
    let (report, lines) = run(&vault, None, &files, &options);
    assert_eq!((report.added, report.paired), (6, 2), "{lines:?}");
    assert_eq!(pairs::library_photos(&vault).unwrap().len(), 4);
    assert_eq!(pairs::count(&vault).unwrap(), 0, "no pair left to offer");
    let id_of = |name: &str| {
        let line = lines
            .iter()
            .find(|l| l["path"] == serde_json::json!(dcim.join(name)))
            .unwrap();
        ImageId::from_hex(line["id"].as_str().unwrap()).unwrap()
    };
    let (raw, jpeg) = (id_of("IMG_0001.NEF"), id_of("IMG_0001.JPG"));
    assert_eq!(vault.photo_of(&jpeg).unwrap().unwrap().photo, raw);
    assert!(vault.holds(&jpeg).unwrap() && !vault.in_library(&jpeg).unwrap());
    assert!(vault.photo_of(&id_of("IMG_0004.JPG")).unwrap().is_none());

    // One step: undone, nothing is a photo nor a file of one; redone, the
    // pairs are back.
    vault.revert(&report.changes).unwrap();
    assert!(pairs::library_photos(&vault).unwrap().is_empty());
    assert!(vault.photo_of(&jpeg).unwrap().is_none());
    vault.replay(&report.changes).unwrap();
    assert_eq!(pairs::library_photos(&vault).unwrap().len(), 4);
    assert_eq!(vault.photo_of(&jpeg).unwrap().unwrap().photo, raw);

    // Imported again, duplicates kept: the JPEGs are held, not photos of
    // their own again.
    let again = Options {
        duplicates: Duplicates::Keep,
        ..options
    };
    let (report, lines) = run(&vault, None, &files, &again);
    assert_eq!(report.paired, 0, "{lines:?}");
    assert_eq!(pairs::library_photos(&vault).unwrap().len(), 4, "{lines:?}");
    assert_eq!(status_of(&lines, &dcim.join("IMG_0001.JPG")), "skipped");
    assert_eq!(vault.photo_of(&jpeg).unwrap().unwrap().photo, raw);
}

#[test]
fn an_import_gives_every_photo_its_metadata_template_and_refuses_an_unknown_one() {
    let place = Place::new("template");
    picture(&place.join("in/a.png"), 0, 1.0, 0);
    picture(&place.join("in/b.png"), 1, 1.0, 1);
    let vault = vault();
    vault
        .set_library_document(
            helios_vault::meta::TEMPLATES_NS,
            helios_vault::meta::TEMPLATES_KEY,
            Some(&serde_json::json!({ "templates": [{
                "name": "Studio",
                "fields": { "creator": "Ann", "copyright": "(c) Ann" },
                "keywords": ["studio"],
            }] })),
        )
        .unwrap();
    // An unknown template: refused before any file is read.
    let mut options = Options::default();
    helios_library::import_profile::read(
        &serde_json::json!({ "apply": { "template": "Nope" } }),
        &mut options,
    )
    .unwrap();
    let jobs = Jobs::new(Arc::default());
    let refused = import::import(
        &vault,
        &jobs,
        &[place.join("in")],
        &options,
        1000,
        &mut |_| {},
    )
    .unwrap_err();
    assert!(refused.contains("no template named `Nope`"), "{refused}");
    assert!(vault.images().unwrap().is_empty());
    // The template named: every photo gets its fields and keywords, even
    // when the params claim it copied in with values of their own.
    let mut options = Options::default();
    helios_library::import_profile::read(
        &serde_json::json!({ "apply": {
            "keywords": ["trip"],
            "template": "Studio",
            "resolved": true,
            "fields": { "creator": "Mallory" },
        } }),
        &mut options,
    )
    .unwrap();
    let (report, _) = run(&vault, None, &[place.join("in")], &options);
    assert_eq!(report.added, 2, "{report:?}");
    for image in vault.images().unwrap() {
        let fields = vault
            .fields_of(&[image.id], &["creator", "copyright", "tags"])
            .unwrap();
        assert_eq!(fields[0]["creator"], "Ann", "{fields:?}");
        assert_eq!(fields[0]["copyright"], "(c) Ann");
        assert_eq!(fields[0]["tags"], serde_json::json!(["studio", "trip"]));
    }
    // The import history keeps the values the import gave.
    let records = helios_library::import_history::list(&vault, None).unwrap();
    let record = records.first().unwrap();
    let apply = &record.choices["apply"];
    assert_eq!(apply["template"], "Studio", "{apply}");
    assert!(apply.get("fields").is_none(), "arguments only: {apply}");
    let copied = record.template.as_ref().unwrap();
    assert_eq!(copied.template, "Studio");
    assert_eq!(copied.fields["creator"], "Ann");
}

#[test]
fn a_resumed_import_keeps_the_template_values_it_started_with() {
    let place = Place::new("template-resumed");
    picture(&place.join("in/a.png"), 0, 1.0, 0);
    let vault = vault();
    let templates = |creator: &str| {
        serde_json::json!({ "templates": [{
            "name": "Studio",
            "fields": { "creator": creator },
        }] })
    };
    let set = |doc| {
        vault
            .set_library_document(
                helios_vault::meta::TEMPLATES_NS,
                helios_vault::meta::TEMPLATES_KEY,
                Some(&doc),
            )
            .unwrap();
    };
    set(templates("Ann"));
    let mut options = Options::default();
    helios_library::import_profile::read(
        &serde_json::json!({ "apply": { "template": "Studio" } }),
        &mut options,
    )
    .unwrap();
    // The import starts: the template is copied in (as a scan's parts
    // share it), then edited while the import goes on.
    let started = helios_library::import_profile::resolved(&vault, &options)
        .unwrap()
        .into_owned();
    set(templates("Bob"));
    let (report, _) = run(&vault, None, &[place.join("in")], &started);
    assert_eq!(report.added, 1, "{report:?}");
    let image = vault.images().unwrap()[0].id;
    let fields = vault.fields_of(&[image], &["creator"]).unwrap();
    assert_eq!(fields[0]["creator"], "Ann", "{fields:?}");
    let records = helios_library::import_history::list(&vault, None).unwrap();
    let copied = records.first().unwrap().template.clone().unwrap();
    assert_eq!(copied.fields["creator"], "Ann");
}
