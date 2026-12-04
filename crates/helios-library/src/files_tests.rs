use helios_vault_sqlite::SqliteStore;

use super::*;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "helios-files-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn vault(dir: &Path) -> Vault<SqliteStore> {
    Vault::new(SqliteStore::open(&dir.join("v.db")).unwrap())
}

/// A photo at `dir/name` with `bytes`, imported.
fn photo(vault: &Vault<SqliteStore>, dir: &Path, name: &str, bytes: &[u8]) -> ImageId {
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    vault.import_file(&path, 1).unwrap()
}

fn path_of(vault: &Vault<SqliteStore>, id: &ImageId) -> PathBuf {
    vault.locations(id).unwrap()[0].path.clone()
}

#[test]
fn a_sidecar_follows_the_new_name_of_its_image() {
    assert_eq!(sidecar_name("a.jpg.xmp", "a.jpg", "b.jpg"), "b.jpg.xmp");
    assert_eq!(
        sidecar_name("IMG_1.CR2.xmp", "IMG_1.CR2", "2024-01.CR2"),
        "2024-01.CR2.xmp"
    );
    assert_eq!(
        sidecar_name("IMG_1_01.CR2.xmp", "IMG_1.CR2", "x.CR2"),
        "x_01.CR2.xmp"
    );
    assert_eq!(
        sidecar_name("IMG_1.cr2.XMP", "IMG_1.CR2", "x.CR2"),
        "x.CR2.XMP"
    );
}

#[test]
fn rename_by_pattern_takes_the_sidecars_and_their_kept_hash_along() {
    let dir = temp("rename");
    let vault = vault(&dir);
    let id = photo(&vault, &dir.join("p"), "a.jpg", b"one");
    // darktable's duplicate sidecar, and Helios's own written one.
    std::fs::write(dir.join("p/a_01.jpg.xmp"), b"<x/>").unwrap();
    let saved = crate::sidecars::start(&vault, &[id], &[], "t", 1).unwrap();
    crate::sidecars::work(&vault, &saved.id, None, 1).unwrap();
    assert!(dir.join("p/a.jpg.xmp").exists());

    let action = Action::Rename {
        pattern: "{stem}-x{seq:2}".into(),
    };
    let preview = plan(&vault, &[id], &action, &[]).unwrap();
    assert_eq!(preview.len(), 1);
    assert_eq!(preview[0].to, dir.join("p/a-x01.jpg"));
    assert_eq!(preview[0].sidecars.len(), 2, "{preview:?}");
    assert!(dir.join("p/a.jpg").exists(), "a preview moves nothing");

    let job = start(&vault, &[id], action, &[], "t", 2).unwrap();
    let job = work(&vault, &job.id, &[], None, 2).unwrap();
    assert!(job.done);
    assert_eq!(job.count(Outcome::Done), 1);
    for gone in ["a.jpg", "a.jpg.xmp", "a_01.jpg.xmp"] {
        assert!(!dir.join("p").join(gone).exists(), "{gone} left behind");
    }
    for there in ["a-x01.jpg", "a-x01.jpg.xmp", "a-x01_01.jpg.xmp"] {
        assert!(dir.join("p").join(there).exists(), "{there} not there");
    }
    assert_eq!(path_of(&vault, &id), dir.join("p/a-x01.jpg"));
    assert!(
        crate::sidecars::written_hash(&vault, &dir.join("p/a-x01.jpg.xmp"))
            .unwrap()
            .is_some(),
        "the kept hash follows the sidecar: not \"changed outside\""
    );
    assert!(
        crate::sidecars::written_hash(&vault, &dir.join("p/a.jpg.xmp"))
            .unwrap()
            .is_none()
    );
}

#[test]
fn move_takes_the_sidecars_and_undo_puts_everything_back() {
    let dir = temp("move");
    let vault = vault(&dir);
    let a = photo(&vault, &dir.join("in"), "a.jpg", b"aaa");
    let b = photo(&vault, &dir.join("in"), "b.jpg", b"bbbb");
    std::fs::write(dir.join("in/a.jpg.xmp"), b"<x/>").unwrap();
    let to = dir.join("out/sub");
    let job = start(
        &vault,
        &[a, b],
        Action::Move { folder: to.clone() },
        &[],
        "t",
        2,
    )
    .unwrap();
    let job = work(&vault, &job.id, &[], None, 2).unwrap();
    assert_eq!(job.count(Outcome::Done), 2);
    assert!(to.join("a.jpg").exists() && to.join("a.jpg.xmp").exists());
    assert!(to.join("b.jpg").exists());
    assert!(!dir.join("in/a.jpg.xmp").exists());
    assert_eq!(path_of(&vault, &b), to.join("b.jpg"));

    let undo = reverse(&vault, &job.id, "t", 3).unwrap();
    assert_eq!(undo.action, Action::Undo { of: job.id.clone() });
    let undo = work(&vault, &undo.id, &[], None, 3).unwrap();
    assert!(undo.done);
    assert!(dir.join("in/a.jpg").exists() && dir.join("in/a.jpg.xmp").exists());
    assert_eq!(path_of(&vault, &a), dir.join("in/a.jpg"));
    assert!(!to.join("a.jpg").exists());
}

#[test]
fn undo_fails_only_the_files_whose_old_place_was_taken() {
    let dir = temp("undo-taken");
    let vault = vault(&dir);
    let a = photo(&vault, &dir.join("in"), "a.jpg", b"aaa");
    let b = photo(&vault, &dir.join("in"), "b.jpg", b"bbbb");
    let to = dir.join("out");
    let job = start(
        &vault,
        &[a, b],
        Action::Move { folder: to.clone() },
        &[],
        "t",
        2,
    )
    .unwrap();
    work(&vault, &job.id, &[], None, 2).unwrap();
    std::fs::write(dir.join("in/a.jpg"), b"someone else").unwrap();
    let undo = reverse(&vault, &job.id, "t", 3).unwrap();
    let undo = work(&vault, &undo.id, &[], None, 3).unwrap();
    assert!(!undo.done);
    assert_eq!(undo.count(Outcome::Failed), 1);
    assert_eq!(undo.count(Outcome::Done), 1);
    assert_eq!(path_of(&vault, &b), dir.join("in/b.jpg"));
    assert_eq!(path_of(&vault, &a), to.join("a.jpg"), "a stays where it is");
}

#[test]
fn a_job_stopped_half_way_resumes_where_it_stopped() {
    let dir = temp("resume");
    let vault = vault(&dir);
    let a = photo(&vault, &dir.join("in"), "a.jpg", b"aaa");
    let b = photo(&vault, &dir.join("in"), "b.jpg", b"bbbb");
    std::fs::write(dir.join("in/a.jpg.xmp"), b"<x/>").unwrap();
    let to = dir.join("out");
    let job = start(
        &vault,
        &[a, b],
        Action::Move { folder: to.clone() },
        &[],
        "t",
        2,
    )
    .unwrap();
    // Killed after moving a.jpg, before its sidecar and its record.
    std::fs::create_dir_all(&to).unwrap();
    std::fs::rename(dir.join("in/a.jpg"), to.join("a.jpg")).unwrap();
    assert_eq!(unfinished(&vault).unwrap().len(), 1, "kept as unfinished");

    let job = work(&vault, &job.id, &[], None, 3).unwrap();
    assert!(job.done, "{job:?}");
    assert_eq!(job.count(Outcome::Done), 2);
    assert!(to.join("a.jpg.xmp").exists(), "its sidecar followed");
    assert_eq!(path_of(&vault, &a), to.join("a.jpg"));
    assert_eq!(path_of(&vault, &b), to.join("b.jpg"));
    assert!(unfinished(&vault).unwrap().is_empty());
}

#[test]
fn a_name_collision_is_refused_before_anything_moves() {
    let dir = temp("collision");
    let vault = vault(&dir);
    let a = photo(&vault, &dir.join("in"), "a.jpg", b"aaa");
    let b = photo(&vault, &dir.join("in"), "b.jpg", b"bbbb");
    // Two photos, one name.
    let same = Action::Rename {
        pattern: "same".into(),
    };
    let preview = plan(&vault, &[a, b], &same, &[]).unwrap();
    assert!(preview.iter().all(|s| s.outcome == Outcome::Collision));
    let err = start(&vault, &[a, b], same, &[], "t", 2).unwrap_err();
    assert!(err.contains("2 name collisions"), "{err}");
    // A file already there.
    std::fs::create_dir_all(dir.join("out")).unwrap();
    std::fs::write(dir.join("out/a.jpg"), b"other").unwrap();
    let err = start(
        &vault,
        &[a, b],
        Action::Move {
            folder: dir.join("out"),
        },
        &[],
        "t",
        2,
    )
    .unwrap_err();
    assert!(err.contains("already exists"), "{err}");
    assert!(dir.join("in/a.jpg").exists() && dir.join("in/b.jpg").exists());
    assert!(list(&vault).unwrap().is_empty(), "no job kept");
    // Renaming a photo to its own name is no collision.
    let own = Action::Rename {
        pattern: "{stem}".into(),
    };
    assert!(start(&vault, &[a], own, &[], "t", 2).is_ok());
}

#[test]
fn a_node_copy_is_refused_with_its_reason() {
    let remote = Location::seen(
        PathBuf::from(format!("{}vault1/p/a.jpg", helios_vault::REMOTE)),
        3,
        0,
        0,
    );
    let why = refusal(&remote, &[]).unwrap();
    assert!(why.contains("another node"), "{why}");
}

#[test]
fn find_missing_folder_relinks_by_prefix_then_by_content() {
    let dir = temp("relink");
    let vault = vault(&dir);
    let a = photo(&vault, &dir.join("old/2024"), "a.jpg", b"aaa");
    let b = photo(&vault, &dir.join("old/2024"), "b.jpg", b"bbbb");
    let c = photo(&vault, &dir.join("old"), "c.jpg", b"ccccc");
    // The folder moved outside Helios, one file renamed on the way.
    std::fs::rename(dir.join("old"), dir.join("new")).unwrap();
    std::fs::rename(dir.join("new/c.jpg"), dir.join("new/c-renamed.jpg")).unwrap();
    vault.repair(&[], 2).unwrap();
    assert!(!vault.locations(&a).unwrap()[0].present());

    let done = relink(&vault, &dir.join("old"), &dir.join("new"), &[], 3).unwrap();
    assert_eq!(
        done,
        Relinked {
            found: 2,
            by_content: 1,
            missing: 0
        }
    );
    assert_eq!(path_of(&vault, &a), dir.join("new/2024/a.jpg"));
    assert_eq!(path_of(&vault, &b), dir.join("new/2024/b.jpg"));
    assert!(
        vault
            .locations(&c)
            .unwrap()
            .iter()
            .any(|l| l.present() && l.path == dir.join("new/c-renamed.jpg"))
    );
    assert!(relink(&vault, &dir.join("old"), &dir.join("nowhere"), &[], 3).is_err());
}

/// A copy to another disk that comes out short.
fn short_copy(from: &Path, to: &Path) -> Result<(), String> {
    let bytes = std::fs::read(from).map_err(|e| e.to_string())?;
    std::fs::write(to, &bytes[..bytes.len() / 2]).map_err(|e| e.to_string())
}

/// A copy to another disk with one byte changed.
fn corrupt_copy(from: &Path, to: &Path) -> Result<(), String> {
    let mut bytes = std::fs::read(from).map_err(|e| e.to_string())?;
    bytes[0] ^= 0xff;
    std::fs::write(to, &bytes).map_err(|e| e.to_string())
}

#[test]
fn a_bad_copy_to_another_disk_keeps_the_original_and_fails_the_file() {
    for copy in [short_copy as Copy, corrupt_copy] {
        let dir = temp("bad-copy");
        let vault = vault(&dir);
        let a = photo(&vault, &dir.join("in"), "a.jpg", b"original bytes");
        let to = dir.join("other-disk");
        let job = start(
            &vault,
            &[a],
            Action::Move { folder: to.clone() },
            &[],
            "t",
            2,
        )
        .unwrap();
        let job = work_with(&vault, &job.id, &[], None, 3, Some(copy)).unwrap();
        assert!(!job.done);
        assert_eq!(job.count(Outcome::Failed), 1);
        assert!(
            job.steps[0]
                .reason
                .as_deref()
                .unwrap_or_default()
                .contains("does not match"),
            "{:?}",
            job.steps[0].reason
        );
        assert_eq!(
            std::fs::read(dir.join("in/a.jpg")).unwrap(),
            b"original bytes",
            "the original survives"
        );
        assert!(!to.join("a.jpg").exists());
        assert!(
            !to.join(".a.jpg.helios-part").exists(),
            "no partial copy left"
        );
        assert_eq!(path_of(&vault, &a), dir.join("in/a.jpg"));
    }
}

#[test]
fn a_good_copy_to_another_disk_lands_and_only_then_the_original_goes() {
    let dir = temp("good-copy");
    let vault = vault(&dir);
    let a = photo(&vault, &dir.join("in"), "a.jpg", b"original bytes");
    std::fs::write(dir.join("in/a.jpg.xmp"), b"<x/>").unwrap();
    let to = dir.join("other-disk");
    let job = start(
        &vault,
        &[a],
        Action::Move { folder: to.clone() },
        &[],
        "t",
        2,
    )
    .unwrap();
    let job = work_with(&vault, &job.id, &[], None, 3, Some(std_copy)).unwrap();
    assert!(job.done, "{job:?}");
    assert_eq!(std::fs::read(to.join("a.jpg")).unwrap(), b"original bytes");
    assert!(to.join("a.jpg.xmp").exists());
    assert!(!dir.join("in/a.jpg").exists());
    assert!(!to.join(".a.jpg.helios-part").exists());
    assert_eq!(path_of(&vault, &a), to.join("a.jpg"));
}

#[test]
fn a_move_stopped_between_copy_and_delete_finishes_by_deleting_the_original() {
    let dir = temp("copy-stop");
    let vault = vault(&dir);
    let a = photo(&vault, &dir.join("in"), "a.jpg", b"same");
    let to = dir.join("out");
    let job = start(
        &vault,
        &[a],
        Action::Move { folder: to.clone() },
        &[],
        "t",
        2,
    )
    .unwrap();
    std::fs::create_dir_all(&to).unwrap();
    std::fs::copy(dir.join("in/a.jpg"), to.join("a.jpg")).unwrap();
    let job = work(&vault, &job.id, &[], None, 3).unwrap();
    assert!(job.done, "{job:?}");
    assert!(!dir.join("in/a.jpg").exists());
    assert_eq!(path_of(&vault, &a), to.join("a.jpg"));
}
