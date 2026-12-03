//! The contract every [`Store`] must pass: the vault's rules and budgets
//! hold whatever keeps the rows.
//!
//! ```ignore
//! helios_vault::contract::check(|| helios_vault_sqlite::SqliteStore::in_memory().unwrap());
//! ```

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use std::sync::Arc;

use helios_core::{Bus, ContentHash, Describe};
use serde_json::json;

use crate::fields::{Command, LABELS, Op, Order, PICKED, Query, RATING, REJECTED, Sort, TAGS};
use crate::storage::VolumeId;
use crate::{Image, ImageId, Location, Presence, Store, ToRead, Vault};

/// Runs the virtual folder scenarios ([`crate::vfolders`]) against fresh
/// stores made by `make`; [`check`] runs them too.
pub fn check_vfolders<S: Store>(make: impl Fn() -> S) {
    vfolders_link_photos_many_to_many_and_count_them_once(make());
    a_vfolder_moves_renames_and_deletes_only_as_the_rules_say(make());
    vfolder_changes_are_undone_and_redone(make());
    placing_in_a_vfolder_makes_its_path_once(make());
    seeding_vfolders_runs_once(make());
    the_vfolder_key_selects_by_virtual_path(make());
}

/// Runs every scenario against fresh stores made by `make`.
pub fn check<S: Store>(make: impl Fn() -> S) {
    check_vfolders(&make);
    images_are_added_once(make());
    locations_belong_to_one_image_and_round_trip(make());
    import_reads_only_what_changed(make(), &scratch("import"));
    repair_relinks_by_content_reading_as_little_as_possible(make(), &scratch("repair"));
    repair_leaves_offline_locations_alone(make(), &scratch("offline"));
    fields_round_trip_and_come_in_one_batch(make());
    queries_filter_and_order(make());
    queries_filter_by_labels_flags_and_tags(make());
    queries_sort_by_every_order_in_one_query(make());
    tags_are_a_free_set(make());
    commands_skip_unchanged_values_coalesce_and_audit(make());
    the_audit_reads_after_a_sequence_in_order(make());
    cursors_cost_one_query_and_report_deltas(make());
    library_rows_come_with_their_locations_and_moves_show_in_deltas(make());
    versions_are_content_addressed_and_heads_follow_forks_and_merges(make());
    documents_round_trip_by_namespace(make());
    transactions_keep_all_or_nothing(make());
    a_batch_failing_at_its_audit_row_leaves_nothing(make());
    label_commands_keep_what_another_writer_added(make());
    taking_a_reject_back_keeps_the_stars(make());
    a_default_never_overwrites_a_choice(make());
    a_stale_writer_changes_only_its_own_fields(make());
    an_edit_is_saved_step_by_step_and_reopened_at_its_head(make());
    removals_forget_rows_and_refuse_what_is_still_named(make());
    a_step_is_reverted_and_replayed_keeping_the_files(make(), &scratch("undo"));
    an_image_off_the_library_never_shows_in_a_library_read(make());
    sightings_are_kept_one_per_place(make());
    sightings_move_to_another_volume_whole(make());
    listings_record_and_keep_what_was_read(make());
    the_map_reads_by_kind_newest_first(make());
    forgetting_and_pruning_never_touch_the_library(make());
    capture_fields_are_read_only_and_a_date_range_is_one_query(make());
    queries_filter_by_every_library_term_in_one_query(make());
    search_texts_select_as_their_terms_did(make());
    facets_count_each_value_in_one_query(make());
    folders_count_their_photos_and_those_below_in_one_query(make());
    albums_are_made_filled_renamed_and_forgotten(make());
    an_album_s_changes_are_undone_and_redone(make());
    the_quick_collection_toggles_clears_and_saves(make());
    an_older_vault_s_quick_collection_is_the_first_and_the_target(make());
    quick_collections_are_named_with_a_target(make());
    smart_album_rules_select_in_one_query(make());
    relative_dates_follow_the_query_s_clock(make());
    import_sessions_select_their_photos_in_one_query(make());
    smart_albums_scope_count_and_undo(make());
    album_sets_nest_scope_the_union_and_move(make());
    culling_fields_filter_count_sort_and_rule(make());
    a_rotation_turns_resets_and_undoes(make());
    a_group_edit_is_one_step_mixed_fields_kept(make());
    a_position_is_read_once_edited_searched_and_undone(make());
    keyword_branches_filter_rename_merge_and_undo(make());
    a_keyword_is_found_under_its_synonyms(make());
    a_rename_carries_every_reference_to_the_keyword(make());
    a_duplicate_is_a_new_head_beside_its_source(make());
    a_copy_is_picked_as_current_removed_and_brought_back(make());
    promises_are_created_progressed_settled_and_listed(make());
    photo_files_are_one_photo_s_rows_read_by_photo_file_and_window(make());
    removing_an_image_drops_its_photo_file_rows(make());
    files_attach_detach_hold_and_undo(make());
    two_photos_are_paired_unpaired_and_undone(make());
    pairing_refuses_what_is_no_pair(make());
    extractor_results_are_kept_or_go_with_their_run(make());
}

/// For a store with read handles ([`Store::reader`]): a read that is not
/// part of a write never waits for one. With the writer held in an open
/// transaction (a write as long as you like), reading an image, its edit
/// head, its fields and the stacks answers within `deadline`, from what
/// was committed before; once the write commits, the next read sees it.
pub fn reads_do_not_wait_for_a_write<S: Store>(s: S, deadline: std::time::Duration) {
    use crate::EditSession;
    let v = Vault::new(with_images(s, 2));
    assert!(v.has_readers(), "the store gives the vault read handles");
    let (a, b) = (image(1).id, image(2).id);
    let read = |v: &Vault<S>| {
        assert!(v.image(&a).unwrap().is_some());
        let (_, head) = EditSession::open(v, a).unwrap();
        assert!(head.is_none(), "no edit committed");
        assert!(v.stacks().unwrap().is_empty());
        v.fields_of(&[a, b], &[RATING]).unwrap()
    };
    std::thread::scope(|scope| {
        let mut writer = v.store.lock().unwrap();
        writer.begin().unwrap();
        writer.set_field(&a, RATING, Some(&json!(4))).unwrap();
        writer.set_field(&b, RATING, Some(&json!(2))).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let v = &v;
        scope.spawn(move || tx.send(read(v)).unwrap());
        // On a timeout the panic drops the writer, so the reader ends.
        let rows = rx
            .recv_timeout(deadline)
            .expect("a read waited for the write held open");
        assert!(
            rows.iter().all(std::collections::BTreeMap::is_empty),
            "a read sees only what is committed: {rows:?}"
        );
        writer.commit().unwrap();
    });
    let rows = v.fields_of(&[a, b], &[RATING]).unwrap();
    assert_eq!(rows[0][RATING], json!(4), "the committed write is read");
    assert_eq!(rows[1][RATING], json!(2), "the committed write is read");
}

/// Capture fields are written whole by `set_captures` (a value not read
/// is cleared), refused to commands, read back as a [`Capture`], and a
/// capture range selects in the one query a cursor opens with; the
/// backfill's progress is kept in the same transaction, and images gone
/// meanwhile are passed over.
fn capture_fields_are_read_only_and_a_date_range_is_one_query<S: Store>(s: S) {
    use crate::capture::{self, Backfill, Capture, day_start};
    let v = Vault::new(with_images(s, 4));
    let ids: Vec<ImageId> = (1..=4).map(|i| image(i).id).collect();
    let june = |day: i64, hour: i64| {
        (day_start("2024-06-01").unwrap() + (day - 1) * 86_400 + hour * 3600) as f64
    };
    let shot = |captured: f64| Capture {
        captured: Some(captured),
        offset: Some(120),
        captured_from: Some("exif".into()),
        make: Some("Nikon".into()),
        model: Some("Z 8".into()),
        lens: Some("NIKKOR Z 24-120mm f/4 S".into()),
        focal_length: Some(35.0),
        aperture: Some(5.6),
        shutter: Some(1.0 / 250.0),
        iso: Some(400),
        width: Some(8256),
        height: Some(5504),
        orientation: Some(1),
        file_type: Some("nef".into()),
        gps: None,
    };
    let gone = ImageId(ContentHash([99; 32]));
    let progress = Backfill {
        after: Some(ids[2].hex()),
        done: 3,
        total: 4,
        read: 2,
        kept: 1,
        finished: false,
        gps: true,
    };
    let written = v
        .set_captures(
            &[
                (ids[0], shot(june(1, 23) + 0.25)),
                (ids[1], shot(june(2, 0))),
                (ids[2], shot(june(3, 12))),
                (gone, shot(june(1, 1))),
            ],
            Some(&progress),
        )
        .unwrap();
    assert_eq!(written, 3, "an image gone meanwhile is passed over");
    assert_eq!(v.backfill().unwrap(), Some(progress));
    let back = v.captures_of(&ids).unwrap();
    assert_eq!(back[0], Some(shot(june(1, 23) + 0.25)));
    assert_eq!(back[3], None, "never captured");
    assert_eq!(back[0].as_ref().unwrap().day(), Some((2024, 6, 1)));
    // Read-only: no command changes them, and nothing is audited.
    let refused = v
        .apply(
            &[Command::set(ids[0], capture::ISO, json!(800))],
            "user",
            None,
            1,
        )
        .unwrap_err();
    assert!(refused.contains("read from the file"), "{refused}");
    assert!(v.audit(&ids[0]).unwrap().is_empty());
    // Written again whole: what the file no longer says is cleared.
    let lens_only = Capture {
        lens: Some("manual lens".into()),
        ..Capture::default()
    };
    v.set_captures(&[(ids[2], lens_only.clone())], None)
        .unwrap();
    assert_eq!(v.captures_of(&ids[2..3]).unwrap()[0], Some(lens_only));
    v.set_captures(&[(ids[2], shot(june(3, 12)))], None)
        .unwrap();
    // The first of June, by the camera's clock: one query.
    let q0 = v.reads().queries;
    let first = v
        .open_cursor(Query {
            captured_from: day_start("2024-06-01"),
            captured_before: day_start("2024-06-02"),
            ..Query::default()
        })
        .unwrap();
    assert_eq!(
        v.reads().queries - q0,
        1,
        "a date range is the cursor's one query"
    );
    assert_eq!(v.cursor_ids(first.id, 0, 9).unwrap(), [ids[0]]);
    // Open ends, and a range with other criteria.
    let from_second = v
        .open_cursor(Query {
            captured_from: day_start("2024-06-02"),
            ..Query::default()
        })
        .unwrap();
    assert_eq!(
        v.cursor_ids(from_second.id, 0, 9).unwrap(),
        [ids[1], ids[2]]
    );
    v.apply(&[Command::set(ids[2], RATING, json!(4))], "user", None, 2)
        .unwrap();
    let rated_before_third = v
        .open_cursor(Query {
            captured_before: day_start("2024-06-04"),
            min_rating: Some(3),
            ..Query::default()
        })
        .unwrap();
    assert_eq!(v.cursor_ids(rated_before_third.id, 0, 9).unwrap(), [ids[2]]);
    // Captures move the catalog: a cursor's refresh lists them again.
    let delta_before = v.refresh(first.id).unwrap();
    assert!(delta_before.changed);
    v.set_captures(&[(ids[3], shot(june(1, 8)))], None).unwrap();
    let delta = v.refresh(first.id).unwrap();
    assert_eq!(delta.inserted, [ids[3]]);
}

fn on(volume: &str, rel: &str, size: u64, seen: u64) -> crate::Sighting {
    crate::Sighting {
        volume: Some(VolumeId(volume.into())),
        rel_path: Some(rel.into()),
        ..crate::Sighting::seen(PathBuf::from("/m").join(rel), size, 5, seen, "import")
    }
}

/// Two volumes found to be one: every sighting of the first moves to the
/// same place on the second, Library ones included; a place the second
/// holds already keeps its own.
fn sightings_move_to_another_volume_whole<S: Store>(s: S) {
    let v = Vault::new(s);
    let a = image(1);
    v.transaction(|s| s.add_to_library(&a).map(|_| ())).unwrap();
    let (from, to) = (
        VolumeId("remote:svc:svc-2".into()),
        VolumeId("remote:svc:svc-1".into()),
    );
    let mut lib = on(from.as_str(), "item-a", 101, 10);
    lib.image = Some(a.id);
    v.record_sighting(&lib).unwrap();
    v.record_sighting(&on(from.as_str(), "item-b", 102, 11))
        .unwrap();
    v.record_sighting(&on(from.as_str(), "item-c", 103, 12))
        .unwrap();
    let theirs = on(to.as_str(), "item-c", 999, 13);
    v.record_sighting(&theirs).unwrap();
    assert_eq!(v.move_sightings(&from, &to).unwrap(), 2);
    assert!(
        v.sightings_under(Some(&from), Path::new(""))
            .unwrap()
            .is_empty()
    );
    let moved = v.sightings_under(Some(&to), Path::new("")).unwrap();
    assert_eq!(moved.len(), 3, "{moved:?}");
    assert_eq!(v.sightings(&a.id).unwrap()[0].volume.as_ref(), Some(&to));
    let c = moved
        .iter()
        .find(|s| s.rel_path.as_deref() == Some(Path::new("item-c")))
        .unwrap();
    assert_eq!(c.size, 999, "the place held keeps its own");
    assert_eq!(v.move_sightings(&from, &to).unwrap(), 0, "once is enough");
}

/// A listing records each file at its place; listed again unchanged it
/// keeps what was read of it, changed it is read again, and a library
/// file changed in place keeps its location for the map job.
fn listings_record_and_keep_what_was_read<S: Store>(s: S) {
    let v = Vault::new(s);
    let a = image(1);
    v.transaction(|s| s.add_to_library(&a).map(|_| ())).unwrap();
    let mut first = on("uuid:d", "shoot/x.cr3", 101, 10);
    first.partial = Some(a.partial);
    first.camera = Some("Z 8".into());
    let lib = crate::Sighting {
        image: Some(a.id),
        ..on("uuid:d", "lib/y.cr3", 101, 10)
    };
    assert_eq!(v.record_listed(&[first.clone(), lib.clone()]).unwrap(), 2);
    let d = VolumeId("uuid:d".into());
    // Unchanged: the new listing read nothing, the old reading stays.
    let again = crate::Sighting {
        seen_by: "dialog".into(),
        ..on("uuid:d", "shoot/x.cr3", 101, 20)
    };
    v.record_listed(std::slice::from_ref(&again)).unwrap();
    let got = v
        .sighting_at(Some(&d), Some(Path::new("shoot/x.cr3")), Path::new("/x"))
        .unwrap()
        .unwrap();
    assert_eq!(got.partial, Some(a.partial));
    assert_eq!(got.camera.as_deref(), Some("Z 8"));
    assert_eq!((got.first_seen, got.last_seen), (10, 20));
    assert_eq!(got.seen_by, "import", "what listed it first");
    // Changed in place: read again.
    let changed = crate::Sighting {
        modified: 6,
        ..on("uuid:d", "shoot/x.cr3", 101, 30)
    };
    v.record_listed(&[changed]).unwrap();
    let got = v
        .sighting_at(Some(&d), Some(Path::new("shoot/x.cr3")), Path::new("/x"))
        .unwrap()
        .unwrap();
    assert_eq!((got.partial, got.camera), (None, None));
    // A library file changed in place is left to the map job.
    let lib_changed = crate::Sighting {
        size: 999,
        ..on("uuid:d", "lib/y.cr3", 999, 30)
    };
    assert_eq!(v.record_listed(&[lib_changed]).unwrap(), 0);
    assert_eq!(v.sightings(&a.id).unwrap().len(), 1);
    // A folder and below.
    assert_eq!(
        v.sightings_under(Some(&d), Path::new("shoot"))
            .unwrap()
            .len(),
        1
    );
    assert_eq!(v.sightings_under(Some(&d), Path::new("")).unwrap().len(), 2);
    assert_eq!(
        v.sightings_under(Some(&d), Path::new("sho")).unwrap().len(),
        0
    );
    let loose = crate::Sighting::seen(PathBuf::from("/tmp/p/q.jpg"), 3, 4, 5, "drop");
    v.record_listed(&[loose]).unwrap();
    assert_eq!(
        v.sightings_under(None, Path::new("/tmp/p")).unwrap().len(),
        1
    );
    assert_eq!(
        v.sightings_under(None, Path::new("/tmp/pp")).unwrap().len(),
        0
    );
}

/// What the map job reads: files with no partial hash, newest first;
/// library files, verified longest ago first; duplicates to confirm.
fn the_map_reads_by_kind_newest_first<S: Store>(mut s: S) {
    let (a, b) = (image(1), image(2));
    s.add_to_library(&a).unwrap();
    s.add_to_library(&b).unwrap();
    s.set_library_flag(&b.id, &crate::LibraryFlag::default())
        .unwrap();
    let old = on("uuid:d", "a.jpg", 7, 10);
    let new = on("uuid:e", "b.jpg", 7, 20);
    let mut gone = on("uuid:d", "c.jpg", 7, 30);
    gone.presence = Presence::Missing;
    let mut dup = on("uuid:d", "dup.cr3", a.size, 5);
    dup.partial = Some(a.partial);
    let mut lib1 = on("uuid:d", "l1.cr3", a.size, 5);
    lib1.partial = Some(a.partial);
    lib1.image = Some(a.id);
    lib1.last_verified = Some(50);
    let mut lib2 = on("uuid:d", "l2.cr3", a.size, 5);
    lib2.partial = Some(a.partial);
    lib2.image = Some(a.id);
    lib2.last_verified = Some(40);
    let mut out = on("uuid:d", "out.cr3", b.size, 5);
    out.partial = Some(b.partial);
    out.image = Some(b.id);
    for x in [&old, &new, &gone, &dup, &lib1, &lib2, &out] {
        s.put_sighting(x).unwrap();
    }
    let paths =
        |v: Vec<crate::Sighting>| -> Vec<PathBuf> { v.into_iter().map(|s| s.path).collect() };
    assert_eq!(
        paths(s.sightings_to_read(ToRead::Partial, None, 10).unwrap()),
        [new.path.clone(), old.path.clone()]
    );
    assert_eq!(
        paths(s.sightings_to_read(ToRead::Partial, None, 1).unwrap()),
        std::slice::from_ref(&new.path)
    );
    let d = VolumeId("uuid:d".into());
    assert_eq!(
        paths(s.sightings_to_read(ToRead::Partial, Some(&d), 10).unwrap()),
        std::slice::from_ref(&old.path)
    );
    assert_eq!(
        paths(s.sightings_to_read(ToRead::Library, None, 10).unwrap()),
        [lib2.path.clone(), lib1.path.clone()]
    );
    assert_eq!(
        paths(s.sightings_to_read(ToRead::Confirm, None, 10).unwrap()),
        [dup.path.clone()]
    );
}

/// Forgetting a folder or a volume drops what is not in the Library and
/// marks the folder; pruning drops long-missing files, then the oldest
/// past the cap; library sightings stay through both.
fn forgetting_and_pruning_never_touch_the_library<S: Store>(s: S) {
    let v = Vault::new(s);
    let a = image(1);
    v.transaction(|s| s.add_to_library(&a).map(|_| ())).unwrap();
    let mut lib = on("uuid:d", "shoot/l.cr3", a.size, 1);
    lib.image = Some(a.id);
    lib.partial = Some(a.partial);
    let mut rows = vec![lib.clone()];
    for i in 0..4 {
        rows.push(on("uuid:d", &format!("shoot/{i}.jpg"), 7, 10 + i));
    }
    rows.push(on("uuid:d", "other/z.jpg", 7, 1));
    rows.push(on("uuid:e", "shoot/e.jpg", 7, 1));
    v.record_listed(&rows).unwrap();
    let d = VolumeId("uuid:d".into());
    assert_eq!(v.forget(Some(&d), Some(Path::new("shoot")), 99).unwrap(), 4);
    let folder = v.folder(Some(&d), Path::new("shoot")).unwrap().unwrap();
    assert_eq!(folder.state, crate::FolderState::Forgotten);
    assert!(v.forgotten(Some(&d), Path::new("shoot/new/n.jpg")).unwrap());
    assert!(!v.forgotten(Some(&d), Path::new("other/n.jpg")).unwrap());
    assert_eq!(v.sightings(&a.id).unwrap().len(), 1, "the library stays");
    // Listed again on purpose: no longer forgotten.
    v.folder_listed(Some(&d), Path::new("shoot"), 3, 100)
        .unwrap();
    assert!(!v.forgotten(Some(&d), Path::new("shoot/n.jpg")).unwrap());
    // A whole volume.
    assert_eq!(v.forget(Some(&d), None, 99).unwrap(), 1);
    assert_eq!(v.sightings_under(Some(&d), Path::new("")).unwrap().len(), 1);
    // Pruning: missing for long, then the cap, oldest first.
    let e = VolumeId("uuid:e".into());
    let mut rows = Vec::new();
    for i in 0..5 {
        let mut s = on("uuid:e", &format!("p/{i}.jpg"), 7, 100 + i);
        if i == 4 {
            s.presence = Presence::Missing;
            s.last_seen = 50;
        }
        rows.push(s);
    }
    v.record_listed(&rows).unwrap();
    // Six outside the Library, all on e (one missing since 50): the
    // missing one goes, then the cap of 3 drops the two seen longest ago
    // (shoot/e.jpg, then p/0.jpg).
    assert_eq!(v.prune_sightings(3, 60).unwrap(), 3);
    let left: Vec<PathBuf> = v
        .sightings_under(Some(&e), Path::new(""))
        .unwrap()
        .into_iter()
        .filter_map(|s| s.rel_path)
        .collect();
    assert_eq!(
        left,
        [
            PathBuf::from("p/1.jpg"),
            PathBuf::from("p/2.jpg"),
            PathBuf::from("p/3.jpg")
        ],
        "{left:?}"
    );
    assert_eq!(v.sightings(&a.id).unwrap().len(), 1, "the library stays");
}

/// The Library is the flagged images: one taken out of it is in no
/// listing, query, cursor, stack or location list, yet it keeps its rows
/// and its sightings, and putting it back is an undoable step.
fn an_image_off_the_library_never_shows_in_a_library_read<S: Store>(s: S) {
    let v = Vault::new(s);
    let (a, b, c) = (image(1), image(2), image(3));
    v.transaction(|s| {
        for (i, img) in [&a, &b, &c].into_iter().enumerate() {
            assert!(s.add_to_library(img)?);
            s.put_location(&img.id, &location(&format!("/p/{i}.nef")))?;
            s.set_field(&img.id, RATING, Some(&json!(5)))?;
            s.set_field(&img.id, LABELS, Some(&json!(["red"])))?;
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(
        v.library_flag(&a.id).unwrap(),
        Some(crate::LibraryFlag::added()),
        "an image added is in the Library"
    );
    v.create_stack(&[a.id, b.id, c.id], Some(b.id), "user", 1)
        .unwrap();
    let cursor = v.open_cursor(Query::default()).unwrap();
    assert_eq!(cursor.count, 3);
    // Taken out.
    let out = v.set_in_library(&[b.id, b.id], false, "user", 9).unwrap();
    assert_eq!(out.images.len(), 1, "one image, once");
    assert!(out.images[0].changed());
    assert!(!v.in_library(&b.id).unwrap());
    let flag = v.library_flag(&b.id).unwrap().unwrap();
    assert_eq!((flag.at, flag.by.as_deref()), (Some(9), Some("user")));
    let ids = |images: Vec<Image>| images.into_iter().map(|i| i.id).collect::<Vec<_>>();
    assert_eq!(ids(v.images().unwrap()), [a.id, c.id], "images");
    let queries = [
        Query::default(),
        Query {
            min_rating: Some(4),
            ..Query::default()
        },
        Query {
            label: Some("red".into()),
            order: Order::desc(Sort::Rating),
            ..Query::default()
        },
        Query {
            labels: vec!["red".into()],
            flags: vec!["none".into()],
            ..Query::default()
        },
    ];
    for q in &queries {
        assert_eq!(
            v.store.lock().unwrap().select(q).unwrap(),
            [a.id, c.id],
            "{q:?}"
        );
    }
    let delta = v.refresh(cursor.id).unwrap();
    assert_eq!(
        (delta.count, delta.removed.as_slice()),
        (2, [b.id].as_slice())
    );
    assert_eq!(v.rank_of(cursor.id, &b.id).unwrap(), None);
    let fetched: Vec<ImageId> = v
        .fetch(cursor.id, 0, 10, &[RATING])
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(fetched, [a.id, c.id], "cursor rows");
    let located: Vec<ImageId> = v
        .all_locations()
        .unwrap()
        .into_iter()
        .map(|(i, _)| i)
        .collect();
    assert_eq!(located, [a.id, c.id], "every location");
    let stacks = v.stacks().unwrap();
    assert_eq!(stacks.len(), 1);
    assert_eq!(stacks[0].members, [a.id.hex(), c.id.hex()], "stack members");
    assert_eq!(stacks[0].top, a.id.hex(), "a top taken out moves");
    assert_eq!(v.stack(&stacks[0].id).unwrap(), Some(stacks[0].clone()));
    assert_eq!(v.stack_of(&b.id).unwrap(), None);
    assert_eq!(v.describe()["images"], 2);
    // Repair walks the Library: the files are gone, only its locations
    // are marked missing.
    assert_eq!(v.repair(&[], 10).unwrap().lost, 2);
    assert_eq!(v.locations(&b.id).unwrap()[0].presence, Presence::Present);
    // Still known by its id, with its rows and its sightings.
    assert_eq!(v.image(&b.id).unwrap(), Some(b.clone()));
    assert_eq!(v.locations(&b.id).unwrap().len(), 1);
    assert_eq!(
        v.fields_of(&[b.id], &[RATING]).unwrap()[0][RATING],
        json!(5)
    );
    let seen = v.sightings(&b.id).unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(
        (seen[0].image, seen[0].partial),
        (Some(b.id), Some(b.partial))
    );
    assert_eq!(v.sightings_like(seen[0].size, &b.partial).unwrap(), seen);
    assert!(v.at_path(Path::new("/p/1.nef")).unwrap().is_some());
    // A third image out leaves no stack of two.
    v.set_in_library(&[c.id], false, "user", 10).unwrap();
    assert!(v.stacks().unwrap().is_empty());
    assert_eq!(v.stack_of(&a.id).unwrap(), None);
    // The step as a node answers it, read back whole: what the desktop
    // records to undo.
    let sent: crate::Changes = serde_json::from_value(serde_json::to_value(&out).unwrap()).unwrap();
    assert_eq!(sent, out, "a step read back from its JSON");
    // Undo puts the flag back; redo takes it out again.
    v.revert(&sent).unwrap();
    assert!(v.in_library(&b.id).unwrap());
    assert_eq!(ids(v.images().unwrap()), [a.id, b.id]);
    assert_eq!(v.refresh(cursor.id).unwrap().inserted, [b.id]);
    v.replay(&out).unwrap();
    assert!(!v.in_library(&b.id).unwrap());
    assert!(
        v.set_in_library(&[image(9).id], true, "user", 11)
            .unwrap_err()
            .contains("no image")
    );
    // Back in by an import's job: listed again.
    let back = v
        .set_in_library(&[b.id, c.id], true, "import-1", 12)
        .unwrap();
    assert_eq!(back.images.len(), 2);
    assert_eq!(ids(v.images().unwrap()), [a.id, b.id, c.id]);
}

/// A sighting is one file at one place: recorded again it is replaced,
/// keeping when it was first seen; a location is a sighting with an image.
fn sightings_are_kept_one_per_place<S: Store>(mut s: S) {
    let a = image(1);
    s.add_to_library(&a).unwrap();
    let mut loose = crate::Sighting::seen(PathBuf::from("/card/x.cr3"), 101, 5, 20, "dialog");
    loose.partial = Some(a.partial);
    loose.camera = Some("EOS R5".into());
    s.put_sighting(&loose).unwrap();
    assert_eq!(
        s.at_path(Path::new("/card/x.cr3")).unwrap(),
        None,
        "no image yet"
    );
    assert_eq!(s.sightings_like(101, &a.partial).unwrap(), [loose.clone()]);
    assert!(s.sightings_like(102, &a.partial).unwrap().is_empty());
    assert!(s.sightings_of(&a.id).unwrap().is_empty());
    // Seen again later: one row, first seen kept.
    let again = crate::Sighting {
        first_seen: 30,
        last_seen: 30,
        image: Some(a.id),
        ..loose.clone()
    };
    s.put_sighting(&again).unwrap();
    let kept = s.sightings_like(101, &a.partial).unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!((kept[0].first_seen, kept[0].last_seen), (20, 30));
    assert_eq!(s.sightings_of(&a.id).unwrap(), kept);
    // On a volume, the place is the volume and the path there.
    let on = crate::Sighting {
        volume: Some(VolumeId("uuid:card".into())),
        rel_path: Some("DCIM/x.cr3".into()),
        path: PathBuf::from("/media/a/DCIM/x.cr3"),
        ..again.clone()
    };
    s.put_sighting(&on).unwrap();
    let moved = crate::Sighting {
        path: PathBuf::from("/media/b/DCIM/x.cr3"),
        first_seen: 40,
        ..on.clone()
    };
    s.put_sighting(&moved).unwrap();
    let all = s.sightings_of(&a.id).unwrap();
    assert_eq!(all.len(), 2, "{all:?}");
    assert_eq!(all[1].path, PathBuf::from("/media/b/DCIM/x.cr3"));
    assert_eq!(all[1].first_seen, 30, "the earliest kept");
    assert!(
        s.put_sighting(&crate::Sighting {
            image: Some(image(9).id),
            ..loose.clone()
        })
        .unwrap_err()
        .contains("no image")
    );
    assert!(
        s.put_sighting(&crate::Sighting {
            rel_path: None,
            ..on.clone()
        })
        .is_err(),
        "a volume needs its path there"
    );
    // A location at a loose sighting's path takes it over, keeping its
    // glance and first sighting; removing it forgets it.
    let b = image(2);
    s.add_to_library(&b).unwrap();
    let mut file = crate::Sighting::seen(PathBuf::from("/in/y.nef"), 102, 5, 3, "drop");
    file.camera = Some("Z8".into());
    s.put_sighting(&file).unwrap();
    s.put_location(
        &b.id,
        &Location::seen(PathBuf::from("/in/y.nef"), 102, 5, 8),
    )
    .unwrap();
    let as_location = s.sightings_of(&b.id).unwrap();
    assert_eq!(as_location.len(), 1);
    assert_eq!(
        (
            as_location[0].first_seen,
            as_location[0].last_verified,
            as_location[0].partial,
            as_location[0].seen_by.as_str()
        ),
        (3, Some(8), Some(b.partial), "drop")
    );
    assert!(s.remove_location(Path::new("/in/y.nef")).unwrap());
    assert!(s.sightings_of(&b.id).unwrap().is_empty());
    assert!(s.remove_image(&b.id).unwrap());
    assert!(
        s.remove_image(&a.id).unwrap_err().contains("still has"),
        "a sighting names it"
    );
}

fn removals_forget_rows_and_refuse_what_is_still_named<S: Store>(mut s: S) {
    let a = image(1);
    s.add_to_library(&a).unwrap();
    s.put_location(&a.id, &location("/a.nef")).unwrap();
    s.set_field(&a.id, "rating", Some(&json!(3))).unwrap();
    let base = crate::Version::new(a.id, vec![], json!({ "n": 1 }), "user", 1);
    let child = crate::Version::new(a.id, vec![base.id], json!({ "n": 2 }), "user", 2);
    s.put_version(&base).unwrap();
    s.put_version(&child).unwrap();
    assert!(s.remove_image(&a.id).unwrap_err().contains("still has"));
    assert!(s.remove_version(&base.id).unwrap_err().contains("parent"));
    assert!(s.remove_version(&child.id).unwrap());
    assert!(s.remove_version(&base.id).unwrap());
    assert!(!s.remove_version(&base.id).unwrap(), "removed twice");
    assert!(s.remove_location(Path::new("/a.nef")).unwrap());
    assert!(!s.remove_location(Path::new("/a.nef")).unwrap());
    assert!(s.remove_image(&a.id).unwrap());
    assert!(!s.remove_image(&a.id).unwrap());
    assert_eq!(s.image(&a.id).unwrap(), None);
    // Its fields went with it: added again, it holds none.
    s.add_to_library(&a).unwrap();
    assert_eq!(s.field(&a.id, "rating").unwrap(), None);
}

fn a_step_is_reverted_and_replayed_keeping_the_files<S: Store>(s: S, dir: &Path) {
    use crate::{Change, Changes};
    let v = Vault::new(s);
    // One image known before the step, and one file it brings.
    let (old_file, new_file) = (dir.join("old.nef"), dir.join("new.nef"));
    write(&old_file, &content(1, 300));
    write(&new_file, &content(2, 300));
    let old = v.import_file(&old_file, 1).unwrap();
    v.apply(&[Command::set(old, RATING, json!(2))], "user", None, 1)
        .unwrap();
    let old_before = v.rows(&old).unwrap();
    // The step: a new image with its signals, a field and a version; the
    // old one found at a second place, rated by an importer.
    let new = v.import_file(&new_file, 2).unwrap();
    v.set_signals(&new, Some(&json!({ "w": 10 }))).unwrap();
    v.apply(&[Command::set(new, RATING, json!(5))], "importer", None, 2)
        .unwrap();
    let kept = crate::Version::new(new, vec![], json!({ "dt": 1 }), "import:xmp", 2);
    v.add_version(&kept).unwrap();
    let copy = dir.join("copy-of-old.nef");
    std::fs::copy(&old_file, &copy).unwrap();
    v.import_hashed(&copy, old, 2).unwrap();
    v.apply(&[Command::set(old, RATING, json!(4))], "importer", None, 2)
        .unwrap();
    let changes = Changes {
        images: vec![
            Change {
                image: old,
                before: old_before.clone(),
                after: v.rows(&old).unwrap(),
            },
            Change {
                image: new,
                before: None,
                after: v.rows(&new).unwrap(),
            },
        ],
        ..Changes::default()
    };
    assert!(changes.images.iter().all(Change::changed));
    let after: Vec<_> = changes.images.iter().map(|c| c.after.clone()).collect();

    let undone = v.revert(&changes).unwrap();
    assert_eq!((undone.removed, undone.changed, undone.kept), (1, 1, 0));
    assert_eq!(v.image(&new).unwrap(), None, "the new image is forgotten");
    assert_eq!(v.signals(&new).unwrap(), None);
    assert!(v.versions(&new).unwrap().is_empty());
    assert_eq!(v.rows(&old).unwrap(), old_before, "the old image as it was");
    for f in [&old_file, &new_file, &copy] {
        assert!(f.is_file(), "{} stays on disk", f.display());
    }

    let redone = v.replay(&changes).unwrap();
    assert_eq!((redone.restored, redone.changed), (1, 1));
    let now: Vec<_> = [old, new].iter().map(|i| v.rows(i).unwrap()).collect();
    assert_eq!(now, after, "redo puts every row back");

    // Changed since: a rating given after the redo stays, and an image
    // edited since is kept by the next undo.
    v.apply(&[Command::set(old, RATING, json!(1))], "user", None, 3)
        .unwrap();
    let edit = crate::Version::new(new, vec![kept.id], json!({ "dt": 2 }), "user", 3);
    v.add_version(&edit).unwrap();
    let again = v.revert(&changes).unwrap();
    assert_eq!(again.kept, 1, "{again:?}");
    assert!(v.image(&new).unwrap().is_some(), "an edited image stays");
    let old_now = v.rows(&old).unwrap().unwrap();
    assert_eq!(old_now.fields[RATING], json!(1), "a later rating stays");
    assert_eq!(old_now.locations.len(), 1, "the second place is forgotten");
    for f in [&old_file, &new_file, &copy] {
        assert!(f.is_file(), "{} stays on disk", f.display());
    }
}

fn an_edit_is_saved_step_by_step_and_reopened_at_its_head<S: Store>(s: S) {
    use crate::EditSession;
    let bus = Arc::new(Bus::new());
    let v = Vault::new(with_images(s, 1)).with_bus(bus.clone());
    let a = image(1).id;
    let edit = |ev: f64| {
        json!({ "modules": [{ "name": "exp", "module": "exposure",
        "params": { "exposure": { "float": ev } } }] })
    };
    let (mut session, head) = EditSession::open(&v, a).unwrap();
    assert!(head.is_none(), "never edited");
    let first = session
        .save(&v, edit(1.0), "set exposure", "user", 1)
        .unwrap();
    assert!(first.is_some());
    assert!(
        session
            .save(&v, edit(1.0), "set exposure", "user", 2)
            .unwrap()
            .is_none(),
        "a step that changed nothing is not saved"
    );
    // A drag saved while it goes, then at its end with the same values:
    // the end is saved too, so the history names the finished gesture.
    session
        .save_in_progress(&v, edit(1.5), "drag exposure", "user", 3)
        .unwrap()
        .unwrap();
    let end = session
        .save(&v, edit(1.5), "drag exposure", "user", 4)
        .unwrap()
        .unwrap();
    assert_eq!(session.steps(), 3);
    let saved: Vec<_> = bus
        .since(0)
        .into_iter()
        .filter(|e| e.kind == "helios.edit.saved")
        .map(|e| {
            (
                e.payload["step"].as_u64().unwrap(),
                e.payload["label"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        saved,
        [
            (1, "set exposure".to_string()),
            (2, "drag exposure (in progress)".to_string()),
            (3, "drag exposure".to_string()),
        ]
    );
    // Reopened: the head is the last step, its history the chain.
    let (mut again, head) = EditSession::open(&v, a).unwrap();
    let head = head.unwrap();
    assert_eq!(head.id, end.id);
    assert_eq!(head.edit, edit(1.5));
    let versions = v.versions(&a).unwrap();
    assert_eq!(versions.len(), 3);
    assert_eq!(v.heads(&a).unwrap().len(), 1, "one line of history");
    // Two sessions continuing the same head make two heads; the newest
    // is the one opened next.
    let (mut other, _) = EditSession::open(&v, a).unwrap();
    other
        .save(&v, edit(2.0), "set exposure", "agent", 10)
        .unwrap();
    again
        .save(&v, edit(0.5), "set exposure", "user", 11)
        .unwrap();
    assert_eq!(v.heads(&a).unwrap().len(), 2, "neither overwrote the other");
    let (_, newest) = EditSession::open(&v, a).unwrap();
    assert_eq!(newest.unwrap().edit, edit(0.5));
}

fn labels_of<S: Store>(v: &Vault<S>, id: ImageId) -> Option<serde_json::Value> {
    v.fields_of(&[id], &[LABELS]).unwrap()[0]
        .get(LABELS)
        .cloned()
}

/// darktable's "labels wiped on refresh": a writer whose copy of the set
/// is stale adds or removes one label; the label another writer added
/// meanwhile stays, because the vault applies the change to the stored
/// set.
fn label_commands_keep_what_another_writer_added<S: Store>(s: S) {
    let bus = Arc::new(Bus::new());
    let v = Vault::new(with_images(s, 1)).with_bus(bus.clone());
    let a = image(1).id;
    // Both writers saw no label. The agent adds red, then the user, from
    // that stale view, adds blue.
    v.apply(&[Command::add(a, LABELS, "red")], "agent", None, 1)
        .unwrap();
    v.apply(&[Command::add(a, LABELS, "blue")], "user", None, 2)
        .unwrap();
    assert_eq!(labels_of(&v, a), Some(json!(["blue", "red"])));
    // Taking blue off keeps red.
    v.apply(&[Command::remove(a, LABELS, "blue")], "user", None, 3)
        .unwrap();
    assert_eq!(labels_of(&v, a), Some(json!(["red"])));
    // Removing a label that is not there changes nothing: no row, no event.
    let before = bus.last_seq();
    let report = v
        .apply(&[Command::remove(a, LABELS, "green")], "user", None, 4)
        .unwrap();
    assert_eq!((report.changed, report.unchanged), (0, 1));
    assert_eq!(bus.last_seq(), before);
    // A set left empty is cleared, as a set never written.
    v.apply(&[Command::remove(a, LABELS, "red")], "user", None, 5)
        .unwrap();
    assert_eq!(labels_of(&v, a), None);
    // Commands on one field fold in order.
    let folded = v
        .apply(
            &[
                Command::add(a, LABELS, "green"),
                Command::add(a, LABELS, "purple"),
                Command::remove(a, LABELS, "green"),
            ],
            "user",
            None,
            6,
        )
        .unwrap();
    assert_eq!((folded.changed, folded.coalesced), (1, 2));
    assert_eq!(labels_of(&v, a), Some(json!(["purple"])));
    assert!(
        v.apply(&[Command::add(a, RATING, "red")], "user", None, 7)
            .unwrap_err()
            .contains("not a set")
    );
    assert!(
        v.apply(&[Command::add(a, LABELS, "pink")], "user", None, 8)
            .unwrap_err()
            .contains("not one of")
    );
}

/// darktable keeps a reject as rating -1, so taking it back writes 0 and
/// erases the stars. Here the reject is a field of its own.
fn taking_a_reject_back_keeps_the_stars<S: Store>(s: S) {
    let v = Vault::new(with_images(s, 1));
    let a = image(1).id;
    v.apply(&[Command::set(a, RATING, json!(4))], "user", None, 1)
        .unwrap();
    v.apply(&[Command::set(a, REJECTED, json!(true))], "user", None, 2)
        .unwrap();
    let both = |v: &Vault<S>| v.fields_of(&[a], &[RATING, REJECTED]).unwrap()[0].clone();
    assert_eq!(both(&v).get(RATING), Some(&json!(4)));
    assert_eq!(both(&v).get(REJECTED), Some(&json!(true)));
    v.apply(&[Command::clear(a, REJECTED)], "user", None, 3)
        .unwrap();
    assert_eq!(both(&v).get(RATING), Some(&json!(4)), "the stars are back");
    assert_eq!(both(&v).get(REJECTED), None);
    assert!(
        v.apply(&[Command::set(a, RATING, json!(-1))], "user", None, 4)
            .is_err(),
        "a reject is not a rating"
    );
}

/// A default (a sidecar's rating) fills an empty field and never replaces
/// what is there.
fn a_default_never_overwrites_a_choice<S: Store>(s: S) {
    let v = Vault::new(with_images(s, 1));
    let a = image(1).id;
    let default = |stars: i64| Command::with(a, RATING, Op::SetIfAbsent(json!(stars)));
    assert_eq!(
        v.apply(&[default(3)], "import", None, 1).unwrap().changed,
        1
    );
    v.apply(&[Command::set(a, RATING, json!(5))], "user", None, 2)
        .unwrap();
    let report = v.apply(&[default(2)], "import", None, 3).unwrap();
    assert_eq!((report.changed, report.unchanged), (0, 1));
    assert_eq!(
        v.fields_of(&[a], &[RATING]).unwrap()[0].get(RATING),
        Some(&json!(5))
    );
}

/// darktable#22569: a decode job copied the whole image record, decoded,
/// then wrote its stale copy back over a rating set meanwhile. A writer
/// here changes only the fields it names: a job writing what it decoded,
/// from a copy read before the rating changes, races a user rating the
/// image, and every rating survives.
fn a_stale_writer_changes_only_its_own_fields<S: Store>(s: S) {
    let v = Vault::new(with_images(s, 1));
    let a = image(1).id;
    let rounds = 40;
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for i in 0..rounds {
                let stars = i % 5 + 1;
                v.apply(&[Command::set(a, RATING, json!(stars))], "user", None, i)
                    .unwrap();
            }
        });
        scope.spawn(|| {
            // The job's copy, read once before it starts.
            let stale = v.fields_of(&[a], &[RATING, "title"]).unwrap();
            for i in 0..rounds {
                let title = format!("decoded {i}");
                v.apply(
                    &[Command::set(a, "title", json!(title))],
                    "decode",
                    Some(9),
                    i,
                )
                .unwrap();
            }
            drop(stale);
        });
    });
    let now = v.fields_of(&[a], &[RATING, "title"]).unwrap()[0].clone();
    assert_eq!(now.get(RATING), Some(&json!((rounds - 1) % 5 + 1)));
    assert_eq!(
        now.get("title"),
        Some(&json!(format!("decoded {}", rounds - 1)))
    );
    // Every rating the user set is in the trail, each from the one before.
    let ratings: Vec<_> = v
        .audit(&a)
        .unwrap()
        .into_iter()
        .filter(|e| e.field == RATING)
        .collect();
    assert_eq!(ratings.len() as u64, rounds);
    for pair in ratings.windows(2) {
        assert_eq!(pair[1].old, pair[0].new);
    }
}

fn transactions_keep_all_or_nothing<S: Store>(s: S) {
    let mut s = with_images(s, 1);
    let a = image(1).id;
    s.begin().unwrap();
    assert!(s.begin().is_err(), "transactions do not nest");
    s.set_field(&a, "rating", Some(&json!(2))).unwrap();
    s.set_document("config", "user", Some(&json!(1))).unwrap();
    assert_eq!(
        s.field(&a, "rating").unwrap(),
        Some(json!(2)),
        "a transaction reads its own writes"
    );
    s.rollback().unwrap();
    assert_eq!(s.field(&a, "rating").unwrap(), None);
    assert_eq!(s.document("config", "user").unwrap(), None);
    s.begin().unwrap();
    s.set_field(&a, "rating", Some(&json!(3))).unwrap();
    s.commit().unwrap();
    assert_eq!(s.field(&a, "rating").unwrap(), Some(json!(3)));
    assert!(s.commit().is_err(), "nothing left to commit");
    assert!(s.rollback().is_err(), "nothing left to roll back");
}

/// A store whose audit writes fail: the fault lands between a field write
/// and its audit row.
struct FailingAudit<S>(S);

impl<S: Store> Store for FailingAudit<S> {
    fn add_image(&mut self, image: &Image) -> Result<bool, String> {
        self.0.add_image(image)
    }
    fn image(&self, id: &ImageId) -> Result<Option<Image>, String> {
        self.0.image(id)
    }
    fn images(&self) -> Result<Vec<Image>, String> {
        self.0.images()
    }
    fn library_flag(&self, id: &ImageId) -> Result<Option<crate::LibraryFlag>, String> {
        self.0.library_flag(id)
    }
    fn set_library_flag(&mut self, id: &ImageId, flag: &crate::LibraryFlag) -> Result<(), String> {
        self.0.set_library_flag(id, flag)
    }
    fn put_sighting(&mut self, sighting: &crate::Sighting) -> Result<(), String> {
        self.0.put_sighting(sighting)
    }
    fn sightings_of(&self, id: &ImageId) -> Result<Vec<crate::Sighting>, String> {
        self.0.sightings_of(id)
    }
    fn sightings_like(
        &self,
        size: u64,
        partial: &ContentHash,
    ) -> Result<Vec<crate::Sighting>, String> {
        self.0.sightings_like(size, partial)
    }
    fn sighting_at(
        &self,
        volume: Option<&crate::storage::VolumeId>,
        rel_path: Option<&Path>,
        path: &Path,
    ) -> Result<Option<crate::Sighting>, String> {
        self.0.sighting_at(volume, rel_path, path)
    }
    fn sightings_under(
        &self,
        volume: Option<&crate::storage::VolumeId>,
        rel_dir: &Path,
    ) -> Result<Vec<crate::Sighting>, String> {
        self.0.sightings_under(volume, rel_dir)
    }
    fn sightings_to_read(
        &self,
        read: crate::ToRead,
        volume: Option<&crate::storage::VolumeId>,
        limit: usize,
    ) -> Result<Vec<crate::Sighting>, String> {
        self.0.sightings_to_read(read, volume, limit)
    }
    fn forget_sightings(
        &mut self,
        volume: Option<&crate::storage::VolumeId>,
        rel_dir: Option<&Path>,
    ) -> Result<usize, String> {
        self.0.forget_sightings(volume, rel_dir)
    }
    fn prune_sightings(&mut self, limit: usize, missing_before: u64) -> Result<usize, String> {
        self.0.prune_sightings(limit, missing_before)
    }
    fn move_sightings(
        &mut self,
        from: &crate::storage::VolumeId,
        to: &crate::storage::VolumeId,
    ) -> Result<usize, String> {
        self.0.move_sightings(from, to)
    }
    fn put_folder(&mut self, folder: &crate::Folder) -> Result<(), String> {
        self.0.put_folder(folder)
    }
    fn vfolders(&self) -> Result<Vec<crate::vfolders::VFolder>, String> {
        self.0.vfolders()
    }
    fn put_vfolder(&mut self, folder: &crate::vfolders::VFolder) -> Result<(), String> {
        self.0.put_vfolder(folder)
    }
    fn remove_vfolder(&mut self, id: crate::vfolders::FolderId) -> Result<bool, String> {
        self.0.remove_vfolder(id)
    }
    fn vfolder_links(&self) -> Result<Vec<(crate::vfolders::FolderId, ImageId)>, String> {
        self.0.vfolder_links()
    }
    fn link_vfolder(
        &mut self,
        folder: crate::vfolders::FolderId,
        photo: &ImageId,
    ) -> Result<bool, String> {
        self.0.link_vfolder(folder, photo)
    }
    fn unlink_vfolder(
        &mut self,
        folder: crate::vfolders::FolderId,
        photo: &ImageId,
    ) -> Result<bool, String> {
        self.0.unlink_vfolder(folder, photo)
    }
    fn folder(
        &self,
        volume: Option<&crate::storage::VolumeId>,
        rel_dir: &Path,
    ) -> Result<Option<crate::Folder>, String> {
        self.0.folder(volume, rel_dir)
    }
    fn put_location(&mut self, id: &ImageId, location: &Location) -> Result<(), String> {
        self.0.put_location(id, location)
    }
    fn locations(&self, id: &ImageId) -> Result<Vec<Location>, String> {
        self.0.locations(id)
    }
    fn at_path(&self, path: &Path) -> Result<Option<(ImageId, Location)>, String> {
        self.0.at_path(path)
    }
    fn all_locations(&self) -> Result<Vec<(ImageId, Location)>, String> {
        self.0.all_locations()
    }
    fn remove_location(&mut self, path: &Path) -> Result<bool, String> {
        self.0.remove_location(path)
    }
    fn remove_image(&mut self, id: &ImageId) -> Result<bool, String> {
        self.0.remove_image(id)
    }
    fn put_photo_file(&mut self, file: &crate::PhotoFile) -> Result<(), String> {
        self.0.put_photo_file(file)
    }
    fn remove_photo_file(&mut self, image: &ImageId) -> Result<bool, String> {
        self.0.remove_photo_file(image)
    }
    fn photo_of(&self, image: &ImageId) -> Result<Option<crate::PhotoFile>, String> {
        self.0.photo_of(image)
    }
    fn photo_files(&self, photo: &ImageId) -> Result<Vec<crate::PhotoFile>, String> {
        self.0.photo_files(photo)
    }
    fn photo_files_of(&self, photos: &[ImageId]) -> Result<Vec<crate::PhotoFile>, String> {
        self.0.photo_files_of(photos)
    }
    fn field(&self, id: &ImageId, name: &str) -> Result<Option<serde_json::Value>, String> {
        self.0.field(id, name)
    }
    fn set_field(
        &mut self,
        id: &ImageId,
        name: &str,
        value: Option<&serde_json::Value>,
    ) -> Result<(), String> {
        self.0.set_field(id, name, value)
    }
    fn fields_of(
        &self,
        ids: &[ImageId],
        names: &[&str],
    ) -> Result<Vec<std::collections::BTreeMap<String, serde_json::Value>>, String> {
        self.0.fields_of(ids, names)
    }
    fn select(&self, query: &Query) -> Result<Vec<ImageId>, String> {
        self.0.select(query)
    }
    fn facets(
        &self,
        query: &Query,
        backups: Option<&crate::Backups>,
    ) -> Result<crate::Facets, String> {
        self.0.facets(query, backups)
    }
    fn folders(&self, query: &Query) -> Result<crate::VolumeFolders, String> {
        self.0.folders(query)
    }
    fn add_audit(&mut self, _: &crate::AuditEntry) -> Result<u64, String> {
        Err("injected fault".into())
    }
    fn audit(&self, id: &ImageId) -> Result<Vec<crate::AuditEntry>, String> {
        self.0.audit(id)
    }
    fn audit_after(&self, after: u64, limit: usize) -> Result<Vec<crate::AuditEntry>, String> {
        self.0.audit_after(after, limit)
    }
    fn put_version(&mut self, version: &crate::Version) -> Result<bool, String> {
        self.0.put_version(version)
    }
    fn version(&self, id: &crate::VersionId) -> Result<Option<crate::Version>, String> {
        self.0.version(id)
    }
    fn versions(&self, image: &ImageId) -> Result<Vec<crate::Version>, String> {
        self.0.versions(image)
    }
    fn remove_version(&mut self, id: &crate::VersionId) -> Result<bool, String> {
        self.0.remove_version(id)
    }
    fn document(&self, ns: &str, key: &str) -> Result<Option<serde_json::Value>, String> {
        self.0.document(ns, key)
    }
    fn set_document(
        &mut self,
        ns: &str,
        key: &str,
        value: Option<&serde_json::Value>,
    ) -> Result<(), String> {
        self.0.set_document(ns, key, value)
    }
    fn documents(&self, ns: &str) -> Result<Vec<(String, serde_json::Value)>, String> {
        self.0.documents(ns)
    }
    fn begin(&mut self) -> Result<(), String> {
        self.0.begin()
    }
    fn commit(&mut self) -> Result<(), String> {
        self.0.commit()
    }
    fn rollback(&mut self) -> Result<(), String> {
        self.0.rollback()
    }
}

/// Replication reads the changes of every image above its cursor, in
/// order and in pages (`Store::audit_after`).
fn the_audit_reads_after_a_sequence_in_order<S: Store>(s: S) {
    let v = Vault::new(with_images(s, 2));
    let (a, b) = (image(1).id, image(2).id);
    v.apply(&[Command::set(a, "rating", json!(1))], "user", None, 1)
        .unwrap();
    v.apply(&[Command::set(b, "rating", json!(2))], "user", None, 2)
        .unwrap();
    v.apply(&[Command::set(a, "rating", json!(3))], "user", None, 3)
        .unwrap();
    let all = v.audit_after(0, 10).unwrap();
    assert_eq!(all.len(), 3);
    assert!(all.windows(2).all(|w| w[0].seq < w[1].seq), "{all:?}");
    assert_eq!(
        all.iter().map(|e| e.image).collect::<Vec<_>>(),
        vec![a, b, a]
    );
    let page = v.audit_after(all[0].seq, 1).unwrap();
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].seq, all[1].seq);
    assert_eq!(page[0].new, Some(json!(2)));
    assert!(v.audit_after(all[2].seq, 10).unwrap().is_empty());
}

fn a_batch_failing_at_its_audit_row_leaves_nothing<S: Store>(s: S) {
    let bus = Arc::new(Bus::new());
    let v = Vault::new(FailingAudit(with_images(s, 2))).with_bus(bus.clone());
    let (a, b) = (image(1).id, image(2).id);
    let set = |image, value| Command::set(image, "rating", value);
    let failed = v.apply(&[set(a, json!(3)), set(b, json!(4))], "user", None, 1);
    assert!(failed.unwrap_err().contains("injected fault"));
    let rows = v
        .store
        .lock()
        .unwrap()
        .fields_of(&[a, b], &["rating"])
        .unwrap();
    assert!(
        rows.iter().all(std::collections::BTreeMap::is_empty),
        "no field changed without its audit row: {rows:?}"
    );
    assert!(bus.since(0).is_empty(), "nothing announced");
    // The store is usable again: the failed transaction is closed.
    v.store.lock().unwrap().begin().unwrap();
    v.store.lock().unwrap().rollback().unwrap();
}

fn extract_result(key: &str, image: &str, version: u32) -> helios_extract::Extracted {
    helios_extract::Extracted {
        key: key.into(),
        image: image.into(),
        extractor: "animals".into(),
        version,
        def_hash: "d".into(),
        model: "ollama/qwen2.5vl:7b".into(),
        answered: "qwen2.5vl:7b".into(),
        values: std::collections::BTreeMap::from([(
            "animal".to_owned(),
            vec![helios_extract::Value::Label {
                value: "dog".into(),
                p: Some(0.9),
            }],
        )]),
        adjustments: Vec::new(),
        at: 1,
    }
}

/// Extractor results (`extract`): kept ones by extractor and image, the
/// latest version winning, outliving their run; run-only ones by cache
/// key, found by another run while theirs is kept, gone with it.
fn extractor_results_are_kept_or_go_with_their_run<S: Store>(s: S) {
    use crate::extract::Stored;
    use helios_extract::ResultCache as _;
    let v = Vault::new(s);
    v.set_workflow_documents(&[
        ("runs".into(), "r1".into(), Some(json!({}))),
        ("runs".into(), "r2".into(), Some(json!({}))),
    ])
    .unwrap();

    let kept = extract_result("k1", "img-a", 2);
    assert_eq!(
        v.put_extract(&kept, true, Some("r1")).unwrap(),
        Stored::Kept
    );
    let run_only = extract_result("k2", "img-b", 2);
    assert_eq!(
        v.put_extract(&run_only, false, Some("r1")).unwrap(),
        Stored::Run
    );
    assert_eq!(
        v.put_extract(&extract_result("k3", "img-c", 2), false, None)
            .unwrap(),
        Stored::Nowhere
    );
    // An older version never replaces the kept one: it goes with its run.
    let older = extract_result("k0", "img-a", 1);
    assert_eq!(
        v.put_extract(&older, true, Some("r1")).unwrap(),
        Stored::Run
    );
    assert_eq!(
        v.kept_extract("animals", "img-a").unwrap(),
        Some(kept.clone())
    );
    assert_eq!(
        v.kept_extracts("animals").unwrap(),
        std::slice::from_ref(&kept)
    );

    // Found by key: kept, the run's own, another run's; a key kept under
    // another image or extractor is no hit.
    assert_eq!(
        v.cached_extract("k1", "img-a", "animals", Some("r2"))
            .unwrap(),
        Some(kept.clone())
    );
    assert_eq!(
        v.cached_extract("k1", "img-a", "scene", None).unwrap(),
        None
    );
    let cache = v.extract_cache(Some("r2"));
    assert_eq!(
        cache.cached("k2", "img-b", "animals").unwrap(),
        Some(run_only.clone())
    );
    assert_eq!(cache.cached("k3", "img-c", "animals").unwrap(), None);
    assert_eq!(v.run_extracts("r1").unwrap().len(), 2);

    // Removing the run keeps what is kept and drops what is run-only.
    v.workflow_transaction(|tx| tx.remove_run("r1")).unwrap();
    assert!(v.run_extracts("r1").unwrap().is_empty());
    assert_eq!(cache.cached("k2", "img-b", "animals").unwrap(), None);
    assert_eq!(cache.cached("k0", "img-a", "animals").unwrap(), None);
    assert_eq!(cache.cached("k1", "img-a", "animals").unwrap(), Some(kept));
    assert!(v.forget_kept_extract("animals", "img-a").unwrap());
    assert!(!v.forget_kept_extract("animals", "img-a").unwrap());
    assert_eq!(v.kept_extract("animals", "img-a").unwrap(), None);
}

fn documents_round_trip_by_namespace<S: Store>(mut store: S) {
    assert_eq!(store.document("config", "user").unwrap(), None);
    store
        .set_document("config", "user", Some(&json!({ "toml": "a = 1" })))
        .unwrap();
    store
        .set_document("config", "user", Some(&json!({ "toml": "a = 2" })))
        .unwrap();
    store
        .set_document(
            "journal/w",
            "img\u{1f}fetch",
            Some(&json!({ "status": "done" })),
        )
        .unwrap();
    assert_eq!(
        store.document("config", "user").unwrap(),
        Some(json!({ "toml": "a = 2" }))
    );
    assert_eq!(store.documents("config").unwrap().len(), 1);
    assert_eq!(
        store.documents("journal/w").unwrap(),
        [("img\u{1f}fetch".to_string(), json!({ "status": "done" }))]
    );
    store.set_document("config", "user", None).unwrap();
    assert!(store.documents("config").unwrap().is_empty());
}

fn versions_are_content_addressed_and_heads_follow_forks_and_merges<S: Store>(store: S) {
    use crate::versions::Version;

    let bus = Arc::new(Bus::new());
    let vault = Vault::new(store).with_bus(bus.clone());
    let img = image(1);
    let edit = |ev: f64| json!({ "modules": [{ "name": "exp", "module": "exposure", "params": { "exposure": { "float": ev } } }] });
    let first = Version::new(img.id, vec![], edit(0.5), "import:xmp", 10);
    assert!(
        vault.add_version(&first).is_err(),
        "an unknown image has no versions"
    );
    {
        vault.store.lock().unwrap().add_to_library(&img).unwrap();
    }
    assert!(vault.add_version(&first).unwrap());
    // The same edit on the same parents is the same version, whoever and whenever.
    let again = Version::new(img.id, vec![], edit(0.5), "user", 99);
    assert_eq!(again.id, first.id);
    assert!(!vault.add_version(&again).unwrap());

    // Two edits from the same parent: both kept, two heads.
    let user = Version::new(img.id, vec![first.id], edit(1.0), "user", 20).labelled("brighter");
    let agent = Version::new(img.id, vec![first.id], edit(0.8), "agent:a1", 21);
    vault.add_version(&user).unwrap();
    vault.add_version(&agent).unwrap();
    let heads: Vec<_> = vault.heads(&img.id).unwrap().iter().map(|v| v.id).collect();
    assert_eq!(heads, [user.id, agent.id]);
    // A merge has both as parents, in either order the same version.
    let merge = Version::new(img.id, vec![agent.id, user.id], edit(0.9), "user", 30);
    assert_eq!(
        merge.id,
        Version::new(img.id, vec![user.id, agent.id], edit(0.9), "user", 30).id
    );
    vault.add_version(&merge).unwrap();
    assert_eq!(vault.heads(&img.id).unwrap(), std::slice::from_ref(&merge));

    let all = vault.versions(&img.id).unwrap();
    assert_eq!(all.len(), 4);
    assert_eq!(all[0], first);
    assert_eq!(
        vault.version(&user.id).unwrap().unwrap().label.as_deref(),
        Some("brighter")
    );

    // A parent must be a version of the same image.
    let other = image(2);
    vault.store.lock().unwrap().add_to_library(&other).unwrap();
    let stray = Version::new(other.id, vec![first.id], edit(0.1), "user", 40);
    assert!(
        vault
            .add_version(&stray)
            .unwrap_err()
            .contains("another image")
    );

    let announced = bus
        .since(0)
        .iter()
        .filter(|e| e.kind == "helios.vault.version_added")
        .count();
    assert_eq!(announced, 4);
}

fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "helios-vault-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn image(n: u8) -> Image {
    Image {
        id: ImageId(ContentHash([n; 32])),
        size: 100 + u64::from(n),
        partial: ContentHash([n + 1; 32]),
    }
}

fn location(path: &str) -> Location {
    Location::seen(PathBuf::from(path), 101, 5, 7)
}

fn images_are_added_once<S: Store>(mut s: S) {
    assert!(s.add_image(&image(1)).unwrap());
    assert!(!s.add_image(&image(1)).unwrap(), "added twice");
    s.add_image(&image(2)).unwrap();
    assert_eq!(s.image(&image(1).id).unwrap(), Some(image(1)));
    assert_eq!(s.image(&image(9).id).unwrap(), None);
    // Recorded, not imported: off the Library until flagged.
    assert!(s.images().unwrap().is_empty());
    assert!(!s.library_flag(&image(1).id).unwrap().unwrap().in_library);
    assert!(s.add_to_library(&image(1)).unwrap());
    assert!(!s.add_to_library(&image(1)).unwrap(), "flagged twice");
    s.add_to_library(&image(2)).unwrap();
    assert_eq!(s.images().unwrap().len(), 2);
}

fn locations_belong_to_one_image_and_round_trip<S: Store>(mut s: S) {
    assert!(
        s.put_location(&image(1).id, &location("/a.nef"))
            .unwrap_err()
            .contains("no image")
    );
    s.add_to_library(&image(1)).unwrap();
    s.add_to_library(&image(2)).unwrap();
    let lost = Location {
        presence: Presence::Missing,
        ..location("/b.nef")
    };
    // On a volume, unplugged: its volume and path there round-trip too.
    let away = Location {
        volume: Some(VolumeId("uuid:backup".into())),
        rel_path: Some(PathBuf::from("2024/c.nef")),
        presence: Presence::Offline,
        ..location("/media/backup/2024/c.nef")
    };
    s.put_location(&image(1).id, &location("/a.nef")).unwrap();
    s.put_location(&image(1).id, &lost).unwrap();
    s.put_location(&image(1).id, &away).unwrap();
    assert_eq!(
        s.locations(&image(1).id).unwrap(),
        vec![location("/a.nef"), lost.clone(), away.clone()]
    );
    assert_eq!(
        s.at_path(Path::new("/media/backup/2024/c.nef")).unwrap(),
        Some((image(1).id, away))
    );
    assert!(
        s.remove_location(Path::new("/media/backup/2024/c.nef"))
            .unwrap()
    );
    assert_eq!(
        s.at_path(Path::new("/b.nef")).unwrap(),
        Some((image(1).id, lost))
    );
    // A path now holding another image's content belongs to that image.
    s.put_location(&image(2).id, &location("/a.nef")).unwrap();
    assert_eq!(
        s.at_path(Path::new("/a.nef")).unwrap().unwrap().0,
        image(2).id
    );
    assert_eq!(s.locations(&image(1).id).unwrap().len(), 1);
    assert_eq!(s.all_locations().unwrap().len(), 2);
}

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// Bytes of a fake raw: different seeds give different content of `len` bytes.
fn content(seed: u8, len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
        .collect()
}

fn import_reads_only_what_changed<S: Store>(s: S, dir: &Path) {
    let v = Vault::new(s);
    write(&dir.join("a/one.NEF"), &content(1, 200_000));
    write(&dir.join("a/two.dng"), &content(2, 1_000));
    write(&dir.join("a/notes.txt"), b"not an image");
    let first = v.import(dir, 10).unwrap();
    assert_eq!((first.added, first.located, first.unchanged), (2, 0, 0));
    assert_eq!(v.reads().full_hashes, 2);

    let before = v.reads();
    let again = v.import(dir, 20).unwrap();
    assert_eq!(again.unchanged, 2);
    assert_eq!(v.reads(), before, "an unchanged file is never read again");

    write(&dir.join("b/copy.nef"), &content(1, 200_000));
    let copy = v.import(dir, 30).unwrap();
    assert_eq!(
        (copy.added, copy.located),
        (0, 1),
        "the same content is the same image"
    );
    let id = ImageId(ContentHash(*blake3::hash(&content(1, 200_000)).as_bytes()));
    assert_eq!(v.locations(&id).unwrap().len(), 2);
    assert_eq!(v.images().unwrap().len(), 2);
}

/// A copy on an unplugged disk is offline: repair neither marks it
/// missing nor looks for its image elsewhere, and the scan alone brings
/// it back.
fn repair_leaves_offline_locations_alone<S: Store>(s: S, dir: &Path) {
    let v = Vault::new(s);
    write(&dir.join("disk/away.raf"), &content(4, 5_000));
    v.import(&dir.join("disk"), 10).unwrap();
    let (id, at) = v.all_locations().unwrap().remove(0);
    let offline = Location {
        volume: Some(VolumeId("uuid:backup".into())),
        rel_path: Some(PathBuf::from("away.raf")),
        presence: Presence::Offline,
        ..at.clone()
    };
    v.update_locations(&[(id, at.path.clone(), offline.clone())])
        .unwrap();
    // The disk is unplugged: its file is not there.
    std::fs::remove_dir_all(dir.join("disk")).unwrap();
    let before = v.reads();
    let report = v.repair(&[dir], 20).unwrap();
    assert_eq!((report.lost, report.relinked, report.missing), (0, 0, 0));
    assert_eq!(v.reads(), before, "nothing is looked for");
    assert_eq!(v.locations(&id).unwrap(), vec![offline]);
    let _ = std::fs::remove_dir_all(dir);
}

fn repair_relinks_by_content_reading_as_little_as_possible<S: Store>(s: S, dir: &Path) {
    let v = Vault::new(s);
    write(&dir.join("shoot/kept.raf"), &content(1, 300_000));
    write(&dir.join("shoot/moved.raf"), &content(2, 300_000));
    write(&dir.join("shoot/gone.raf"), &content(3, 4_000));
    v.import(&dir.join("shoot"), 10).unwrap();

    std::fs::rename(dir.join("shoot/moved.raf"), dir.join("elsewhere.raf")).unwrap_or_else(|_| {
        write(&dir.join("elsewhere.raf"), &content(2, 300_000));
        std::fs::remove_file(dir.join("shoot/moved.raf")).unwrap();
    });
    std::fs::remove_file(dir.join("shoot/gone.raf")).unwrap();
    // Same size as the moved file, other content: read partially, never fully.
    write(&dir.join("decoy/other.raf"), &content(9, 300_000));
    // Other size: never read at all.
    write(&dir.join("decoy/small.raf"), &content(8, 10));

    let before = v.reads();
    let report = v.repair(&[dir], 20).unwrap();
    assert_eq!((report.lost, report.relinked, report.missing), (2, 1, 1));
    let reads = v.reads();
    assert_eq!(
        reads.full_hashes - before.full_hashes,
        1,
        "only the true candidate is fully hashed"
    );
    assert_eq!(
        reads.partial_hashes - before.partial_hashes,
        2,
        "only same-size files are partially hashed"
    );

    let moved = ImageId(ContentHash(*blake3::hash(&content(2, 300_000)).as_bytes()));
    let present: Vec<PathBuf> = v
        .locations(&moved)
        .unwrap()
        .into_iter()
        .filter(Location::present)
        .map(|l| l.path)
        .collect();
    assert_eq!(present, vec![dir.join("elsewhere.raf")]);
    let _ = std::fs::remove_dir_all(dir);
}

fn with_images<S: Store>(mut s: S, n: u8) -> S {
    for i in 1..=n {
        s.add_to_library(&image(i)).unwrap();
    }
    s
}

fn fields_round_trip_and_come_in_one_batch<S: Store>(s: S) {
    let mut s = with_images(s, 3);
    let (a, b, c) = (image(1).id, image(2).id, image(3).id);
    assert!(
        s.set_field(&image(9).id, "rating", Some(&json!(3)))
            .unwrap_err()
            .contains("no image")
    );
    s.set_field(&a, "rating", Some(&json!(4))).unwrap();
    s.set_field(&a, "labels", Some(&json!(["blue", "red"])))
        .unwrap();
    s.set_field(&b, "title", Some(&json!("Fjord"))).unwrap();
    assert_eq!(s.field(&a, "rating").unwrap(), Some(json!(4)));
    let rows = s.fields_of(&[c, a, b], &["rating", "title"]).unwrap();
    assert_eq!(rows[0].len(), 0, "an image without the fields");
    assert_eq!(rows[1].get("rating"), Some(&json!(4)));
    assert!(!rows[1].contains_key("labels"), "only the fields asked for");
    assert_eq!(rows[2].get("title"), Some(&json!("Fjord")));
    s.set_field(&a, "rating", None).unwrap();
    assert_eq!(s.field(&a, "rating").unwrap(), None);
}

fn queries_filter_and_order<S: Store>(s: S) {
    let mut s = with_images(s, 4);
    let ids: Vec<ImageId> = (1..=4).map(|i| image(i).id).collect();
    s.set_field(&ids[0], "rating", Some(&json!(2))).unwrap();
    s.set_field(&ids[1], "rating", Some(&json!(5))).unwrap();
    s.set_field(&ids[2], "rejected", Some(&json!(true)))
        .unwrap();
    s.set_field(&ids[1], "labels", Some(&json!(["red"])))
        .unwrap();
    s.set_field(&ids[3], "labels", Some(&json!(["blue", "red"])))
        .unwrap();
    assert_eq!(s.select(&Query::default()).unwrap(), ids);
    let rated = Query {
        min_rating: Some(1),
        ..Query::default()
    };
    assert_eq!(s.select(&rated).unwrap(), vec![ids[0], ids[1]]);
    let red = Query {
        label: Some("red".into()),
        ..Query::default()
    };
    assert_eq!(s.select(&red).unwrap(), vec![ids[1], ids[3]]);
    let by_rating = Query {
        order: Order::desc(Sort::Rating),
        ..Query::default()
    };
    assert_eq!(
        s.select(&by_rating).unwrap(),
        vec![ids[1], ids[0], ids[2], ids[3]],
        "unrated counts as 0, then by id"
    );
}

/// Every sort, both ways, in the one query a cursor opens with: the
/// photos without a value last whatever the direction, ties broken the
/// same way (by file name for the capture time, then by id).
fn queries_sort_by_every_order_in_one_query<S: Store>(s: S) {
    let mut s = with_images(s, 5);
    let id = |n: u8| image(n).id;
    let root = Path::new(std::path::MAIN_SEPARATOR_STR);
    let file = |dir: &str, name: &str| Location::seen(root.join(dir).join(name), 101, 5, 7);
    // Names: 1 `e`, 2 `b`, 3 `a`, 4 none (no copy known), 5 `d` (a
    // missing copy at a path before its present one is passed over).
    s.put_location(&id(1), &file("p", "e.nef")).unwrap();
    s.put_location(&id(2), &file("p", "b.nef")).unwrap();
    s.put_location(&id(3), &file("p", "a.nef")).unwrap();
    s.put_location(
        &id(5),
        &Location {
            presence: Presence::Missing,
            ..file("a", "x.nef")
        },
    )
    .unwrap();
    s.put_location(&id(5), &file("q", "d.nef")).unwrap();
    // Taken: 2 and 3 in the same second, 4 never by a camera.
    for (n, at) in [(1, 300), (2, 100), (3, 100), (5, 200)] {
        s.set_field(&id(n), crate::capture::CAPTURED, Some(&json!(at)))
            .unwrap();
    }
    // Imported: 3 at no known time, 4 and 5 at the same.
    for (n, at) in [
        (1, Some(50)),
        (2, Some(10)),
        (3, None),
        (4, Some(30)),
        (5, Some(30)),
    ] {
        let flag = crate::LibraryFlag {
            in_library: true,
            at,
            by: Some("import".into()),
        };
        s.set_library_flag(&id(n), &flag).unwrap();
    }
    // Stars: 3 unrated, 5 at none (both 0), 1 and 4 the same.
    for (n, stars) in [(1, 2), (2, 5), (4, 2), (5, 0)] {
        s.set_field(&id(n), RATING, Some(&json!(stars))).unwrap();
    }
    // Edited: 2 last (its newest version), 3 and 4 never.
    for (n, at) in [(1, 7), (2, 3), (2, 9), (5, 1)] {
        let version = crate::Version::new(id(n), vec![], json!({ "at": at }), "user", at);
        s.put_version(&version).unwrap();
    }
    let v = Vault::new(s);
    let cases: [(Sort, [u8; 5], [u8; 5]); 7] = [
        (Sort::Captured, [3, 2, 5, 1, 4], [1, 5, 3, 2, 4]),
        (Sort::Imported, [2, 4, 5, 1, 3], [1, 4, 5, 2, 3]),
        (Sort::Name, [3, 2, 5, 1, 4], [1, 5, 2, 3, 4]),
        (Sort::Rating, [3, 5, 1, 4, 2], [2, 1, 4, 3, 5]),
        (Sort::Edited, [5, 1, 2, 3, 4], [2, 1, 5, 3, 4]),
        (Sort::Size, [1, 2, 3, 4, 5], [5, 4, 3, 2, 1]),
        (Sort::Id, [1, 2, 3, 4, 5], [5, 4, 3, 2, 1]),
    ];
    for (by, ascending, descending) in cases {
        assert_eq!(Sort::parse(by.name()), Some(by));
        for (order, want) in [(Order::asc(by), ascending), (Order::desc(by), descending)] {
            let q0 = v.reads().queries;
            let cursor = v
                .open_cursor(Query {
                    order,
                    ..Query::default()
                })
                .unwrap();
            assert_eq!(v.reads().queries - q0, 1, "{order:?}: one query");
            let got = v.cursor_ids(cursor.id, 0, 10).unwrap();
            let want: Vec<ImageId> = want.into_iter().map(id).collect();
            assert_eq!(got, want, "{order:?}");
            v.close_cursor(cursor.id);
        }
    }
    // A filter keeps the order.
    let rated = Query {
        min_rating: Some(1),
        order: Order::asc(Sort::Rating),
        ..Query::default()
    };
    let got = v.store.lock().unwrap().select(&rated).unwrap();
    assert_eq!(got, [id(1), id(4), id(2)]);
    assert_eq!(Order::default(), Order::ID);
}

fn queries_filter_by_labels_flags_and_tags<S: Store>(s: S) {
    let mut s = with_images(s, 5);
    let ids: Vec<ImageId> = (1..=5).map(|i| image(i).id).collect();
    s.set_field(&ids[0], PICKED, Some(&json!(true))).unwrap();
    s.set_field(&ids[1], REJECTED, Some(&json!(true))).unwrap();
    // Picked, then rejected: the reject wins.
    s.set_field(&ids[2], PICKED, Some(&json!(true))).unwrap();
    s.set_field(&ids[2], REJECTED, Some(&json!(true))).unwrap();
    s.set_field(&ids[0], LABELS, Some(&json!(["red"]))).unwrap();
    s.set_field(&ids[3], LABELS, Some(&json!(["blue", "green"])))
        .unwrap();
    s.set_field(&ids[0], TAGS, Some(&json!(["beach", "sea"])))
        .unwrap();
    s.set_field(&ids[4], TAGS, Some(&json!(["sea"]))).unwrap();
    let q = |f: &dyn Fn(&mut Query)| {
        let mut q = Query::default();
        f(&mut q);
        s.select(&q).unwrap()
    };
    assert_eq!(q(&|q| q.flags = vec!["pick".into()]), vec![ids[0]]);
    assert_eq!(
        q(&|q| q.flags = vec!["reject".into()]),
        vec![ids[1], ids[2]]
    );
    assert_eq!(
        q(&|q| q.flags = vec!["none".into(), "pick".into()]),
        vec![ids[0], ids[3], ids[4]]
    );
    assert_eq!(
        q(&|q| q.labels = vec!["red".into(), "green".into()]),
        vec![ids[0], ids[3]],
        "any of the labels"
    );
    assert_eq!(q(&|q| q.tags = vec!["sea".into()]), vec![ids[0], ids[4]]);
    assert_eq!(
        q(&|q| q.tags = vec!["sea".into(), "beach".into()]),
        vec![ids[0]],
        "every tag"
    );
    assert_eq!(
        q(&|q| {
            q.tags = vec!["sea".into()];
            q.flags = vec!["none".into()];
        }),
        vec![ids[4]]
    );
    let bad = Query {
        flags: vec!["maybe".into()],
        ..Query::default()
    };
    assert!(s.select(&bad).unwrap_err().contains("not a flag"));
}

fn tags_are_a_free_set<S: Store>(s: S) {
    let v = Vault::new(with_images(s, 1));
    let a = image(1).id;
    v.apply(
        &[
            Command::add(a, TAGS, " sea "),
            Command::add(a, TAGS, "Beach trip"),
            Command::add(a, TAGS, "sea"),
        ],
        "user",
        None,
        1,
    )
    .unwrap();
    assert_eq!(
        v.fields_of(&[a], &[TAGS]).unwrap()[0].get(TAGS),
        Some(&json!(["Beach trip", "sea"])),
        "trimmed, sorted, once each"
    );
    v.apply(&[Command::remove(a, TAGS, "sea")], "user", None, 2)
        .unwrap();
    assert_eq!(
        v.fields_of(&[a], &[TAGS]).unwrap()[0].get(TAGS),
        Some(&json!(["Beach trip"]))
    );
    assert!(
        v.apply(&[Command::add(a, TAGS, "  ")], "user", None, 3)
            .unwrap_err()
            .contains("empty tag")
    );
    assert!(
        v.apply(&[Command::add(a, PICKED, "x")], "user", None, 4)
            .unwrap_err()
            .contains("not a set")
    );
}

fn commands_skip_unchanged_values_coalesce_and_audit<S: Store>(s: S) {
    let bus = Arc::new(Bus::new());
    let v = Vault::new(with_images(s, 2)).with_bus(bus.clone());
    let (a, b) = (image(1).id, image(2).id);
    let set = |image, field: &str, value| Command::set(image, field, value);
    let report = v
        .apply(
            &[
                set(a, "rating", json!(3)),
                set(a, "rating", json!(4)),
                set(b, "labels", json!(["red", "blue", "red"])),
            ],
            "user",
            Some(7),
            100,
        )
        .unwrap();
    assert_eq!(
        (report.changed, report.coalesced, report.unchanged),
        (2, 1, 0)
    );
    let again = v
        .apply(
            &[
                set(b, "labels", json!(["blue", "red"])),
                set(a, "rating", json!(4)),
            ],
            "user",
            None,
            101,
        )
        .unwrap();
    assert_eq!(
        (again.changed, again.unchanged),
        (0, 2),
        "equal values are not written"
    );
    let audit = v.audit(&a).unwrap();
    assert_eq!(audit.len(), 1);
    assert_eq!(
        (audit[0].old.clone(), audit[0].new.clone(), audit[0].job),
        (None, Some(json!(4)), Some(7))
    );
    assert_eq!(bus.since(0).len(), 2, "one event per real change");
    let refused = v.apply(
        &[set(a, "rating", json!(1)), set(a, "rating", json!(9))],
        "user",
        None,
        102,
    );
    assert!(
        refused
            .unwrap_err()
            .contains("not a whole number in [0, 5]")
    );
    assert_eq!(
        v.audit(&a).unwrap().len(),
        1,
        "a refused batch writes nothing"
    );
    assert!(
        v.apply(&[set(a, "nope", json!(1))], "user", None, 103)
            .unwrap_err()
            .contains("unknown field")
    );
}

fn cursors_cost_one_query_and_report_deltas<S: Store>(s: S) {
    let v = Vault::new(with_images(s, 5));
    let ids: Vec<ImageId> = (1..=5).map(|i| image(i).id).collect();
    let rate = |image, stars: i64| Command::set(image, "rating", json!(stars));
    v.apply(&[rate(ids[0], 3), rate(ids[2], 5)], "user", None, 1)
        .unwrap();
    let q0 = v.reads().queries;
    let cursor = v
        .open_cursor(Query {
            min_rating: Some(3),
            order: Order::desc(Sort::Rating),
            ..Query::default()
        })
        .unwrap();
    assert_eq!(cursor.count, 2);
    let rows = v.fetch(cursor.id, 0, 50, &["rating", "labels"]).unwrap();
    assert_eq!(
        v.reads().queries - q0,
        2,
        "open = one query, a window = one query, whatever its size"
    );
    assert_eq!(
        rows.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![ids[2], ids[0]]
    );
    assert_eq!(rows[0].fields.get("rating"), Some(&json!(5)));
    assert_eq!(v.rank_of(cursor.id, &ids[0]).unwrap(), Some(1));

    let unchanged = v.refresh(cursor.id).unwrap();
    assert!(!unchanged.changed);
    assert_eq!(
        v.reads().queries - q0,
        2,
        "refreshing an unchanged catalog costs nothing"
    );

    v.apply(&[rate(ids[4], 4), rate(ids[0], 1)], "user", None, 2)
        .unwrap();
    let delta = v.refresh(cursor.id).unwrap();
    assert_eq!(
        (delta.inserted.clone(), delta.removed.clone(), delta.count),
        (vec![ids[4]], vec![ids[0]], 2)
    );
    assert_eq!(v.rank_of(cursor.id, &ids[4]).unwrap(), Some(1));
    v.close_cursor(cursor.id);
    assert!(v.fetch(cursor.id, 0, 1, &[]).is_err());
}

/// A library window reads each image's fields and locations together, in
/// one query whatever its size, as `fields_of` and `locations` give them;
/// a refresh lists the images whose copies moved since.
fn library_rows_come_with_their_locations_and_moves_show_in_deltas<S: Store>(s: S) {
    let mut s = with_images(s, 3);
    let (a, b, c) = (image(1).id, image(2).id, image(3).id);
    let away = Location {
        volume: Some(VolumeId("uuid:backup".into())),
        rel_path: Some("shoot/b.nef".into()),
        presence: Presence::Offline,
        ..location("/media/backup/shoot/b.nef")
    };
    s.put_location(&a, &location("/z/a.nef")).unwrap();
    s.put_location(&a, &location("/y/a2.nef")).unwrap();
    s.put_location(&b, &away).unwrap();
    s.set_field(&a, RATING, Some(&json!(4))).unwrap();
    s.set_field(&b, TAGS, Some(&json!(["x"]))).unwrap();
    let v = Vault::new(s);
    let cursor = v.open_cursor(Query::default()).unwrap();
    let q0 = v.reads().queries;
    let rows = v
        .fetch_library(cursor.id, 0, cursor.count, &[RATING, TAGS])
        .unwrap();
    assert_eq!(v.reads().queries - q0, 1, "a library window is one query");
    assert_eq!(
        rows.iter().map(|r| r.id).collect::<Vec<_>>(),
        v.cursor_ids(cursor.id, 0, cursor.count).unwrap()
    );
    let ids = [a, b, c];
    let fields = v.fields_of(&ids, &[RATING, TAGS]).unwrap();
    for (id, fields) in ids.iter().zip(fields) {
        let row = rows.iter().find(|r| r.id == *id).unwrap();
        assert_eq!(row.fields, fields, "the fields of {}", id.hex());
        assert_eq!(
            row.locations,
            v.locations(id).unwrap(),
            "where {} is",
            id.hex()
        );
    }
    // In the order asked, no field asked, an image with no copy.
    let some = v.library_rows(&[c, a], &[]).unwrap();
    assert_eq!(some.iter().map(|r| r.id).collect::<Vec<_>>(), vec![c, a]);
    assert!(some[0].locations.is_empty() && some[0].fields.is_empty());
    assert_eq!(some[1].locations.len(), 2);
    assert!(v.library_rows(&[], &[RATING]).unwrap().is_empty());

    // A scan finds b's volume plugged in: b's row is read again, nothing
    // else.
    let back = Location {
        presence: Presence::Present,
        ..away.clone()
    };
    v.update_locations(&[(b, away.path.clone(), back)]).unwrap();
    let delta = v.refresh(cursor.id).unwrap();
    assert!(delta.changed);
    assert_eq!(delta.replaced, vec![b]);
    assert!(delta.inserted.is_empty() && delta.removed.is_empty());
    // Read once: the next refresh has nothing new.
    assert!(!v.refresh(cursor.id).unwrap().changed);
    // A field changed: no copy moved.
    v.apply(&[Command::set(c, RATING, json!(2))], "user", None, 9)
        .unwrap();
    assert!(v.refresh(cursor.id).unwrap().replaced.is_empty());
    v.close_cursor(cursor.id);
}

/// The fixture library's top folder, absolute on the running system:
/// `/p`, or `C:\p` on Windows (where `\p` is not absolute).
fn p_root() -> PathBuf {
    let root = if cfg!(windows) { r"C:\" } else { "/" };
    Path::new(root).join("p")
}

/// The Library of the filter and facet scenarios (`docs/design/library.md`,
/// L4), and the backup rule they are measured against: 1 `IMG_0001.CR3`
/// present, tagged `Été`, a verified copy on one backup drive (short of
/// two); 2 `beach.jpg` present, its backup copy not verified; 3 offline,
/// verified on two drives, one off site (met); 4 missing, its backup copy
/// missing too (none); 5 no copy at all (none).
fn library_fixture<S: Store>(s: S) -> (Vault<S>, Vec<ImageId>, crate::Backups) {
    use crate::capture::{CAMERA_MODEL, FILE_TYPE, LENS};
    let mut s = with_images(s, 5);
    let ids: Vec<ImageId> = (1..=5).map(|i| image(i).id).collect();
    let root = p_root();
    let copy = |path: PathBuf, volume: &str, rel: &str, presence: Presence| Location {
        volume: Some(VolumeId(volume.into())),
        rel_path: Some(PathBuf::from(rel)),
        presence,
        ..Location::seen(path, 101, 5, 7)
    };
    let shots = root.join("shots");
    let backup = root.join("backup");
    let placed = [
        (
            0,
            copy(
                shots.join("IMG_0001.CR3"),
                "uuid:lib",
                "shots/IMG_0001.CR3",
                Presence::Present,
            ),
        ),
        (
            0,
            copy(
                backup.join("IMG_0001.CR3"),
                "uuid:b1",
                "a/IMG_0001.CR3",
                Presence::Present,
            ),
        ),
        (
            1,
            copy(
                shots.join("beach.jpg"),
                "uuid:lib",
                "shots/beach.jpg",
                Presence::Present,
            ),
        ),
        (
            1,
            copy(
                backup.join("beach.jpg"),
                "uuid:b1",
                "a/beach.jpg",
                Presence::Present,
            ),
        ),
        (
            2,
            copy(
                root.join("other").join("x.nef"),
                "uuid:lib",
                "other/x.nef",
                Presence::Offline,
            ),
        ),
        (
            2,
            copy(
                backup.join("x.nef"),
                "uuid:b1",
                "a/x.nef",
                Presence::Offline,
            ),
        ),
        (
            2,
            copy(
                root.join("far").join("x.nef"),
                "uuid:b2",
                "x.nef",
                Presence::Offline,
            ),
        ),
        (
            3,
            copy(
                shots.join("y.nef"),
                "uuid:lib",
                "shots/y.nef",
                Presence::Missing,
            ),
        ),
        (
            3,
            copy(
                backup.join("y.nef"),
                "uuid:b1",
                "a/y.nef",
                Presence::Missing,
            ),
        ),
    ];
    for (i, location) in &placed {
        s.put_location(&ids[*i], location).unwrap();
    }
    let verified = |pairs: &[(&str, &str)]| {
        let mut doc = serde_json::Map::new();
        for (volume, rel) in pairs {
            doc.insert(format!("{volume}\t{}", Path::new(rel).display()), json!(5));
        }
        serde_json::Value::Object(doc)
    };
    let docs = [
        (0, verified(&[("uuid:b1", "a/IMG_0001.CR3")])),
        (2, verified(&[("uuid:b1", "a/x.nef"), ("uuid:b2", "x.nef")])),
        (3, verified(&[("uuid:b1", "a/y.nef")])),
    ];
    for (i, doc) in &docs {
        s.set_document(crate::storage::VERIFIED, &ids[*i].hex(), Some(doc))
            .unwrap();
    }
    for (i, field, value) in [
        (0, TAGS, json!(["Été"])),
        (0, LABELS, json!(["red"])),
        (2, LABELS, json!(["blue", "red"])),
        (0, RATING, json!(3)),
        (1, RATING, json!(3)),
        (1, PICKED, json!(true)),
        (0, CAMERA_MODEL, json!("Z 8")),
        (1, CAMERA_MODEL, json!("Z 8")),
        (2, CAMERA_MODEL, json!("R5")),
        (0, LENS, json!("L1")),
        (2, LENS, json!("L2")),
        (0, FILE_TYPE, json!("cr3")),
        (1, FILE_TYPE, json!("jpg")),
        (2, FILE_TYPE, json!("nef")),
    ] {
        s.set_field(&ids[i], field, Some(&value)).unwrap();
    }
    let rule = crate::Backups {
        volumes: vec![
            crate::BackupVolume {
                id: VolumeId("uuid:b1".into()),
                drive: "d1".into(),
                off_site: false,
            },
            crate::BackupVolume {
                id: VolumeId("uuid:b2".into()),
                drive: "d2".into(),
                off_site: true,
            },
        ],
        copies: 2,
        off_site_required: true,
    };
    (Vault::new(s), ids, rule)
}

/// Every term of the Library's filter runs in the one query a cursor
/// opens with: words (in the name the Library shows or a tag, whatever
/// the case, accents included), camera, lens, file type, folder,
/// presence and backup state, alone and together.
fn queries_filter_by_every_library_term_in_one_query<S: Store>(s: S) {
    use crate::{BackupFilter, BackupState};
    let (v, ids, rule) = library_fixture(s);
    let pick = |n: &[usize]| n.iter().map(|&i| ids[i]).collect::<Vec<_>>();
    let run = |f: &dyn Fn(&mut Query)| {
        let mut q = Query::default();
        f(&mut q);
        let q0 = v.reads().queries;
        let cursor = v.open_cursor(q.clone()).unwrap();
        assert_eq!(v.reads().queries - q0, 1, "{q:?}: one query");
        let got = v.cursor_ids(cursor.id, 0, 99).unwrap();
        v.close_cursor(cursor.id);
        got
    };
    let words = |w: &[&str]| {
        let w: Vec<String> = w.iter().map(ToString::to_string).collect();
        run(&|q| q.words.clone_from(&w))
    };
    assert_eq!(words(&["img"]), pick(&[0]), "the name, whatever its case");
    assert_eq!(words(&["BEACH", ".jpg"]), pick(&[1]), "every word");
    assert_eq!(words(&["été"]), pick(&[0]), "a tag, accents folded");
    assert_eq!(
        words(&["x.nef"]),
        pick(&[]),
        "no present copy: the Library names it by its id"
    );
    assert_eq!(words(&[&ids[4].hex()[..8]]), pick(&[4]));
    assert_eq!(run(&|q| q.cameras = vec!["Z 8".into()]), pick(&[0, 1]));
    assert_eq!(run(&|q| q.cameras = vec!["z 8".into()]), pick(&[]), "exact");
    assert_eq!(
        run(&|q| q.lenses = vec!["L2".into(), "L1".into()]),
        pick(&[0, 2])
    );
    assert_eq!(run(&|q| q.file_types = vec!["nef".into()]), pick(&[2]));
    let shots = p_root().join("shots");
    let folder = |f: String| run(&|q| q.folder = Some(f.clone()));
    assert_eq!(folder(shots.display().to_string()), pick(&[0, 1, 3]));
    assert_eq!(
        folder(format!("{}{}", shots.display(), std::path::MAIN_SEPARATOR)),
        pick(&[0, 1, 3])
    );
    assert_eq!(
        folder(shots.display().to_string()[..6].to_string()),
        pick(&[]),
        "a folder, not the start of a name"
    );
    assert_eq!(run(&|q| q.presence = vec![Presence::Offline]), pick(&[2]));
    assert_eq!(
        run(&|q| q.presence = vec![Presence::Missing]),
        pick(&[3, 4])
    );
    assert_eq!(
        run(&|q| q.presence = vec![Presence::Present]),
        pick(&[0, 1])
    );
    let backup = |states: Vec<BackupState>| {
        run(&|q| {
            q.backup = Some(BackupFilter {
                rule: rule.clone(),
                states: states.clone(),
            });
        })
    };
    assert_eq!(backup(vec![BackupState::Short]), pick(&[0]));
    assert_eq!(backup(vec![BackupState::Unverified]), pick(&[1]));
    assert_eq!(backup(vec![BackupState::Met]), pick(&[2]));
    assert_eq!(backup(vec![BackupState::None]), pick(&[3, 4]));
    assert_eq!(
        backup(vec![BackupState::Short, BackupState::Unverified]),
        pick(&[0, 1])
    );
    assert_eq!(backup(vec![]), pick(&[]), "no state: no photo");
    // Every term together, sorted.
    assert_eq!(
        run(&|q| {
            q.words = vec![".".into()];
            q.cameras = vec!["Z 8".into()];
            q.presence = vec![Presence::Present];
            q.min_rating = Some(3);
            q.backup = Some(BackupFilter {
                rule: rule.clone(),
                states: vec![BackupState::Short, BackupState::Unverified],
            });
            q.order = Order::desc(Sort::Name);
        }),
        pick(&[1, 0]),
        "`beach.jpg` after `IMG_0001.CR3`, descending"
    );
}

/// The search text's grammar (`crate::rules::parse_text`) selects, in one
/// query, the photos the Library's own terms selected: each text of the
/// table beside the query its terms always made, and the new terms
/// (`-`, `OR`, presence, backup and culling as rule fields) beside theirs.
fn search_texts_select_as_their_terms_did<S: Store>(s: S) {
    use crate::{BackupFilter, BackupState};
    let (v, ids, rule) = library_fixture(s);
    let shots = p_root().join("shots");
    let run = |q: Query| {
        let q0 = v.reads().queries;
        let cursor = v.open_cursor(q.clone()).unwrap();
        assert_eq!(v.reads().queries - q0, 1, "{q:?}: one query");
        let got = v.cursor_ids(cursor.id, 0, 99).unwrap();
        v.close_cursor(cursor.id);
        got
    };
    let text = |t: &str| {
        run(Query {
            rules: Some(crate::rules::parse_text(t).unwrap()),
            backup_rule: Some(rule.clone()),
            ..Query::default()
        })
    };
    let backup = |states: Vec<BackupState>| {
        Some(BackupFilter {
            rule: rule.clone(),
            states,
        })
    };
    let strings = |v: &[&str]| v.iter().map(ToString::to_string).collect::<Vec<_>>();
    let table: Vec<(String, Query)> = vec![
        (
            "rating>=3".into(),
            Query {
                min_rating: Some(3),
                ..Query::default()
            },
        ),
        (
            "stars:3".into(),
            Query {
                min_rating: Some(3),
                ..Query::default()
            },
        ),
        (
            "label:red label:blue".into(),
            Query {
                labels: strings(&["red", "blue"]),
                ..Query::default()
            },
        ),
        (
            "flag:pick".into(),
            Query {
                flags: strings(&["pick"]),
                ..Query::default()
            },
        ),
        (
            "flag:none".into(),
            Query {
                flags: strings(&["none"]),
                ..Query::default()
            },
        ),
        (
            "#Été".into(),
            Query {
                tags: strings(&["Été"]),
                ..Query::default()
            },
        ),
        (
            "img".into(),
            Query {
                words: strings(&["img"]),
                ..Query::default()
            },
        ),
        (
            "BEACH .jpg".into(),
            Query {
                words: strings(&["BEACH", ".jpg"]),
                ..Query::default()
            },
        ),
        (
            "été".into(),
            Query {
                words: strings(&["été"]),
                ..Query::default()
            },
        ),
        (
            "camera:\"Z 8\"".into(),
            Query {
                cameras: strings(&["Z 8"]),
                ..Query::default()
            },
        ),
        (
            "lens:L2 lens:L1".into(),
            Query {
                lenses: strings(&["L2", "L1"]),
                ..Query::default()
            },
        ),
        (
            "type:NEF".into(),
            Query {
                file_types: strings(&["nef"]),
                ..Query::default()
            },
        ),
        (
            format!("folder:\"{}\"", shots.display()),
            Query {
                folder: Some(shots.display().to_string()),
                ..Query::default()
            },
        ),
        (
            "presence:missing".into(),
            Query {
                presence: vec![Presence::Missing],
                ..Query::default()
            },
        ),
        (
            "presence:present presence:offline".into(),
            Query {
                presence: vec![Presence::Present, Presence::Offline],
                ..Query::default()
            },
        ),
        (
            "backup:met".into(),
            Query {
                backup: backup(vec![BackupState::Met]),
                ..Query::default()
            },
        ),
        (
            "backup:short".into(),
            Query {
                backup: backup(vec![
                    BackupState::Short,
                    BackupState::Unverified,
                    BackupState::None,
                ]),
                ..Query::default()
            },
        ),
        (
            "backup:short backup:unverified".into(),
            Query {
                backup: backup(vec![BackupState::Unverified]),
                ..Query::default()
            },
        ),
        (
            "cull:unmeasured".into(),
            Query {
                cull: strings(&["unmeasured"]),
                ..Query::default()
            },
        ),
        (
            "cull:sharp".into(),
            Query {
                cull: strings(&["sharp"]),
                ..Query::default()
            },
        ),
        (
            ". camera:\"Z 8\" presence:present rating:3 backup:short".into(),
            Query {
                words: strings(&["."]),
                cameras: strings(&["Z 8"]),
                presence: vec![Presence::Present],
                min_rating: Some(3),
                backup: backup(vec![
                    BackupState::Short,
                    BackupState::Unverified,
                    BackupState::None,
                ]),
                ..Query::default()
            },
        ),
    ];
    for (t, old) in &table {
        let want = run(old.clone());
        assert_eq!(text(t), want, "`{t}` selects as {old:?}");
    }
    // What the old terms could not say.
    let pick = |n: &[usize]| n.iter().map(|&i| ids[i]).collect::<Vec<_>>();
    assert_eq!(text("-presence:missing"), pick(&[0, 1, 2]));
    assert_eq!(text("-backup:met"), pick(&[0, 1, 3, 4]));
    assert_eq!(text("(flag:pick OR label:blue)"), pick(&[1, 2]));
    assert_eq!(text("-(camera:R5 OR rating:>=3)"), pick(&[3, 4]));
    assert_eq!(text("+label:red +label:blue"), pick(&[2]));
    assert_eq!(text("-cull:unmeasured"), pick(&[]));
}

/// The count per value of every facet comes in one query, for the whole
/// Library and for a filter.
fn facets_count_each_value_in_one_query<S: Store>(s: S) {
    let (v, _, rule) = library_fixture(s);
    let q0 = v.reads().queries;
    let all = v.facets(&Query::default(), Some(&rule)).unwrap();
    assert_eq!(v.reads().queries - q0, 1, "every facet in one query");
    let want = |pairs: &[(&str, &[(&str, u64)])]| {
        let mut f = crate::Facets::default();
        for (facet, values) in pairs {
            for (value, n) in *values {
                f.add(facet, value, *n);
            }
        }
        f
    };
    assert_eq!(
        all,
        want(&[
            ("rating", &[("0", 3), ("3", 2)]),
            ("label", &[("red", 2), ("blue", 1)]),
            ("flag", &[("pick", 1), ("none", 4)]),
            ("camera", &[("Z 8", 2), ("R5", 1)]),
            ("lens", &[("L1", 1), ("L2", 1)]),
            ("file_type", &[("cr3", 1), ("jpg", 1), ("nef", 1)]),
            (
                "presence",
                &[("present", 2), ("offline", 1), ("missing", 2)]
            ),
            (
                "backup",
                &[("met", 1), ("short", 1), ("unverified", 1), ("none", 2)]
            ),
            ("cull", &[("unmeasured", 5)]),
        ])
    );
    assert_eq!(all.count("camera", "Z 8"), 2);
    // For a filter, without a rule: no backup counts.
    let z8 = Query {
        cameras: vec!["Z 8".into()],
        ..Query::default()
    };
    let some = v.facets(&z8, None).unwrap();
    assert_eq!(
        some,
        want(&[
            ("rating", &[("3", 2)]),
            ("label", &[("red", 1)]),
            ("flag", &[("pick", 1), ("none", 1)]),
            ("camera", &[("Z 8", 2)]),
            ("lens", &[("L1", 1)]),
            ("file_type", &[("cr3", 1), ("jpg", 1)]),
            ("presence", &[("present", 2)]),
            ("cull", &[("unmeasured", 2)]),
        ])
    );
}

/// The culling measures (`crate::cull`): written with the signals, copied
/// to read-only fields, refused to commands; a `cull` filter, its facet,
/// the sharpness sort and a smart album's rule on them each run in one
/// query, the same in every store.
fn culling_fields_filter_count_sort_and_rule<S: Store>(s: S) {
    use crate::cull::{CLIP_WHITE, FOCUS};
    use crate::rules::Rule;
    let (v, ids, _) = library_fixture(s);
    // 0 sharp; 1 sharper but blown; 2 soft with crushed shadows; 3 soft;
    // 4 never measured.
    let measured = [
        (
            0,
            json!({ "cull": 1, "focus": 0.02, "clip_white": [0.0, 0.01, 0.0], "clip_black": [0.0, 0.0, 0.0] }),
        ),
        (
            1,
            json!({ "cull": 1, "focus": 0.05, "clip_white": [0.06, 0.03, 0.0], "clip_black": [0.0, 0.0, 0.0] }),
        ),
        (
            2,
            json!({ "cull": 1, "focus": 0.0002, "clip_white": [0.0, 0.0, 0.0], "clip_black": [0.1, 0.2, 0.1] }),
        ),
    ];
    for (i, doc) in &measured {
        v.set_signals(&ids[*i], Some(doc)).unwrap();
    }
    // A merge (the backfill's write) fills them too, the other keys kept.
    v.set_signals(&ids[3], Some(&json!({ "phash": "00" })))
        .unwrap();
    let mut keys = serde_json::Map::new();
    keys.insert("focus".into(), json!(0.0005));
    assert_eq!(v.merge_signals(&[(ids[3], keys)], None).unwrap(), 1);
    assert_eq!(v.signals(&ids[3]).unwrap().unwrap()["phash"], "00");
    let f = v.fields_of(&ids, &[FOCUS, CLIP_WHITE]).unwrap();
    assert_eq!(f[1].get(CLIP_WHITE), Some(&json!(0.06)));
    assert_eq!(f[3].get(FOCUS), Some(&json!(0.0005)));
    assert!(f[4].is_empty());
    assert!(
        v.apply(&[Command::set(ids[0], FOCUS, json!(1.0))], "user", None, 0)
            .is_err(),
        "read-only"
    );
    let pick = |n: &[usize]| n.iter().map(|&i| ids[i]).collect::<Vec<_>>();
    let open = |q: Query| {
        let q0 = v.reads().queries;
        let cursor = v.open_cursor(q).unwrap();
        assert_eq!(v.reads().queries - q0, 1, "one query");
        let got = v.cursor_ids(cursor.id, 0, 99).unwrap();
        v.close_cursor(cursor.id);
        got
    };
    let states = |names: &[&str]| {
        let mut got = open(Query {
            cull: names.iter().map(|n| (*n).to_string()).collect(),
            ..Query::default()
        });
        got.sort();
        got
    };
    let sorted = |n: &[usize]| {
        let mut p = pick(n);
        p.sort();
        p
    };
    assert_eq!(states(&["sharp"]), sorted(&[0, 1]));
    assert_eq!(states(&["soft"]), sorted(&[2, 3]));
    assert_eq!(states(&["clipped"]), sorted(&[1, 2]));
    assert_eq!(states(&["unmeasured"]), sorted(&[4]));
    assert_eq!(states(&["sharp", "unmeasured"]), sorted(&[0, 1, 4]));
    assert!(
        v.open_cursor(Query {
            cull: vec!["blurry".into()],
            ..Query::default()
        })
        .is_err()
    );
    // The facet: sharp, soft or unmeasured, and clipped beside.
    let q0 = v.reads().queries;
    let facets = v.facets(&Query::default(), None).unwrap();
    assert_eq!(v.reads().queries - q0, 1, "one query");
    assert_eq!(
        facets.of("cull"),
        [("clipped", 2), ("sharp", 2), ("soft", 2), ("unmeasured", 1)]
    );
    // Sharpest first, the unmeasured last.
    assert_eq!(
        open(Query {
            order: Order::desc(Sort::Focus),
            ..Query::default()
        }),
        pick(&[1, 0, 3, 2, 4])
    );
    assert_eq!(
        open(Query {
            order: Order::asc(Sort::Focus),
            ..Query::default()
        }),
        pick(&[2, 3, 0, 1, 4])
    );
    // A smart album "sharp and not clipped".
    let rules = Rule::parse(&json!({"match": "all", "rules": [
        {"field": "focus", "op": ">=", "value": crate::cull::SOFT_FOCUS},
        {"field": "clip_white", "op": "<=", "value": crate::cull::CLIPPED_WHITE},
        {"field": "clip_black", "op": "<=", "value": crate::cull::CLIPPED_BLACK},
    ]}))
    .unwrap();
    assert_eq!(
        open(Query {
            rules: Some(rules),
            ..Query::default()
        }),
        pick(&[0])
    );
    // Signals forgotten: the fields go with them.
    v.set_signals(&ids[0], None).unwrap();
    assert!(v.fields_of(&ids[..1], &[FOCUS]).unwrap()[0].is_empty());
}

/// The folders tree's counts (`docs/design/library.md`, L5): every folder
/// holding a copy and each folder above it, apart for each volume, with
/// how many photos have a copy there or below, in one query; a folder on
/// one volume counts what the `folder:` filter selects.
fn folders_count_their_photos_and_those_below_in_one_query<S: Store>(s: S) {
    let (v, _, _) = library_fixture(s);
    // The fixture's own root, drive and all: a folder key is the real path
    // the store holds (`C:\` on Windows, `/` elsewhere).
    let p = p_root();
    let root = p.parent().expect("the fixture's folder has a root");
    let key = |path: &Path| path.to_string_lossy().into_owned();
    let on = |name: &str| Some(VolumeId(name.into()));
    let q0 = v.reads().queries;
    let all = v.folders(&Query::default()).unwrap();
    assert_eq!(v.reads().queries - q0, 1, "every folder in one query");
    let counts = |rows: &[(&Path, u64)]| -> std::collections::BTreeMap<String, u64> {
        rows.iter().map(|(path, n)| (key(path), *n)).collect()
    };
    let want: crate::VolumeFolders = [
        (
            on("uuid:lib"),
            counts(&[
                (root, 4),
                (&p, 4),
                (&p.join("shots"), 3),
                (&p.join("other"), 1),
            ]),
        ),
        (
            on("uuid:b1"),
            counts(&[(root, 4), (&p, 4), (&p.join("backup"), 4)]),
        ),
        (
            on("uuid:b2"),
            counts(&[(root, 1), (&p, 1), (&p.join("far"), 1)]),
        ),
    ]
    .into_iter()
    .collect();
    assert_eq!(all, want);
    for dir in ["shots", "other", "backup", "far"] {
        let folder = key(&p.join(dir));
        let n = all.values().find_map(|f| f.get(&folder)).unwrap();
        let cursor = v
            .open_cursor(Query {
                folder: Some(folder.clone()),
                ..Query::default()
            })
            .unwrap();
        v.close_cursor(cursor.id);
        assert_eq!(cursor.count as u64, *n, "{folder}: as `folder:` selects");
    }
    // Within a filter: its photos only.
    let z8 = Query {
        cameras: vec!["Z 8".into()],
        ..Query::default()
    };
    let some = v.folders(&z8).unwrap();
    let lib = &some[&on("uuid:lib")];
    assert_eq!(lib.get(&key(&p.join("shots"))), Some(&2));
    assert_eq!(lib.get(&key(&p.join("other"))), None);
    assert_eq!(some.get(&on("uuid:b2")), None);
}

/// An import session of the import history (`docs/design/library.md`,
/// the Imports section): `import` selects the photos it brought in,
/// `imported` those of sessions in a time range or a relative period, in
/// the one query a cursor opens with.
fn import_sessions_select_their_photos_in_one_query<S: Store>(s: S) {
    use crate::capture::day_start;
    use crate::rules::Rule;
    let v = Vault::new(with_images(s, 5));
    let ids: Vec<ImageId> = (1..=5).map(|i| image(i).id).collect();
    let at = |day: &str, hour: i64| day_start(day).unwrap() + hour * 3600;
    let session = |key: &str, when: i64, n: &[usize]| {
        let images: Vec<String> = n.iter().map(|&i| ids[i].hex()).collect();
        v.set_library_document(
            "import/history",
            key,
            Some(&json!({ "when": when, "images": images })),
        )
        .unwrap();
    };
    session("a", at("2024-06-15", 10), &[0, 1]);
    session("b", at("2024-06-01", 10), &[2]);
    let pick = |n: &[usize]| {
        let mut out: Vec<ImageId> = n.iter().map(|&i| ids[i]).collect();
        out.sort();
        out
    };
    let run = |rule: serde_json::Value| {
        let rules = Rule::parse(&json!({"match": "all", "rules": [rule]})).unwrap();
        let q0 = v.reads().queries;
        let cursor = v
            .open_cursor(Query {
                rules: Some(rules),
                now: Some(at("2024-06-15", 15)),
                ..Query::default()
            })
            .unwrap();
        assert_eq!(v.reads().queries - q0, 1, "one query");
        let mut got = v.cursor_ids(cursor.id, 0, 99).unwrap();
        v.close_cursor(cursor.id);
        got.sort();
        got
    };
    let import = |op: &str, id: &str| run(json!({"field": "import", "op": op, "value": id}));
    assert_eq!(import("in", "a"), pick(&[0, 1]));
    assert_eq!(import("in", "b"), pick(&[2]));
    assert_eq!(import("not_in", "a"), pick(&[2, 3, 4]));
    assert_eq!(import("in", "gone"), pick(&[]));
    let imported = |op: &str, value: serde_json::Value| {
        run(json!({"field": "imported", "op": op, "value": value}))
    };
    assert_eq!(imported(">=", json!(at("2024-06-10", 0))), pick(&[0, 1]));
    assert_eq!(
        imported("<", json!(at("2024-06-10", 0))),
        pick(&[2]),
        "a photo in no session never matches"
    );
    assert_eq!(
        imported("within", json!({"last": 7, "unit": "days"})),
        pick(&[0, 1])
    );
    assert_eq!(
        imported("within", json!({"last": 1, "unit": "months"})),
        pick(&[0, 1, 2])
    );
}

/// The photos of an album, as a query selects them.
fn in_album<S: Store>(v: &Vault<S>, album: &str) -> Vec<ImageId> {
    let c = v
        .open_cursor(Query {
            album: Some(album.into()),
            ..Query::default()
        })
        .unwrap();
    let ids = v.cursor_ids(c.id, 0, 100).unwrap();
    v.close_cursor(c.id);
    ids
}

/// Albums (`docs/design/library.md`, L6): made with a key from their
/// name, names unique whatever the case, filled and emptied, listed by
/// name, forgotten; a query on an album selects its photos.
fn albums_are_made_filled_renamed_and_forgotten<S: Store>(s: S) {
    let v = Vault::new(with_images(s, 3));
    let id = |n: u8| image(n).id;
    let (a, _) = v.create_album(None, " Trip ", &[id(1), id(1)]).unwrap();
    assert_eq!((a.id.as_str(), a.name.as_str()), ("trip", "Trip"));
    assert_eq!(a.images, vec![id(1).hex()]);
    assert!(
        v.create_album(None, "TRIP", &[]).is_err(),
        "names are unique"
    );
    assert!(v.create_album(Some("trip"), "Other", &[]).is_err());
    assert!(v.create_album(None, " ", &[]).is_err());
    v.add_to_album("trip", &[id(3), id(1)]).unwrap();
    assert_eq!(in_album(&v, "trip"), vec![id(1), id(3)]);
    v.remove_from_album("trip", &[id(1)]).unwrap();
    assert_eq!(in_album(&v, "trip"), vec![id(3)]);
    assert_eq!(v.rename_album("trip", "Summer").unwrap().documents.len(), 1);
    assert!(v.rename_album("trip", "Summer").unwrap().is_empty());
    v.create_album(Some("b"), "Beach", &[]).unwrap();
    let names: Vec<String> = v.albums().unwrap().into_iter().map(|a| a.name).collect();
    assert_eq!(names, ["Beach", "Summer"]);
    assert!(v.rename_album("b", "summer").is_err());
    v.delete_album("trip").unwrap();
    assert!(v.album("trip").unwrap().is_none());
    assert!(in_album(&v, "trip").is_empty(), "no album, no photo");
    assert!(v.delete_album("trip").is_err());
    assert!(v.add_to_album("nope", &[id(1)]).is_err());
}

/// An album's changes are steps: undone and redone, a document changed
/// since left alone.
fn an_album_s_changes_are_undone_and_redone<S: Store>(s: S) {
    let v = Vault::new(with_images(s, 3));
    let id = |n: u8| image(n).id;
    let (_, made) = v.create_album(None, "Trip", &[id(1)]).unwrap();
    let added = v.add_to_album("trip", &[id(2)]).unwrap();
    v.revert(&added).unwrap();
    assert_eq!(in_album(&v, "trip"), vec![id(1)]);
    v.replay(&added).unwrap();
    assert_eq!(in_album(&v, "trip"), vec![id(1), id(2)]);
    let gone = v.delete_album("trip").unwrap();
    v.revert(&gone).unwrap();
    assert_eq!(v.album("trip").unwrap().unwrap().images.len(), 2);
    v.add_to_album("trip", &[id(3)]).unwrap();
    let kept = v.revert(&made).unwrap();
    assert_eq!(kept.kept, 1);
    assert_eq!(in_album(&v, "trip").len(), 3);
}

/// The quick collection (`docs/design/library.md`, L6): B toggles photos
/// in and out (all in: out; else the missing ones in), a query on it
/// selects them, each change undone; it is no album (not listed, its key
/// never taken by one); "Save as album" keeps its photos and empties it
/// or not, in one change.
fn the_quick_collection_toggles_clears_and_saves<S: Store>(s: S) {
    use crate::collections::QUICK;
    let v = Vault::new(with_images(s, 3));
    let id = |n: u8| image(n).id;
    assert!(v.quick_collection().unwrap().is_empty());
    assert!(in_album(&v, QUICK).is_empty(), "never filled: empty");
    let (added, _) = v.toggle_quick(&[id(1), id(3)]).unwrap();
    assert!(added);
    assert_eq!(in_album(&v, QUICK), vec![id(1), id(3)]);
    // One of two in: the other is put in.
    let (added, _) = v.toggle_quick(&[id(2), id(3)]).unwrap();
    assert!(added);
    assert_eq!(in_album(&v, QUICK), vec![id(1), id(2), id(3)]);
    // All in: taken out, undone, redone.
    let (added, out) = v.toggle_quick(&[id(2)]).unwrap();
    assert!(!added);
    assert_eq!(in_album(&v, QUICK), vec![id(1), id(3)]);
    // As a node's client gets them: in JSON, read back whole.
    let read: crate::Changes = serde_json::from_value(serde_json::to_value(&out).unwrap()).unwrap();
    assert_eq!(read, out);
    let out = read;
    v.revert(&out).unwrap();
    assert_eq!(in_album(&v, QUICK).len(), 3);
    v.replay(&out).unwrap();
    assert_eq!(v.quick_collection().unwrap(), [id(1).hex(), id(3).hex()]);
    // Not an album: not listed, its key never an album's.
    assert!(v.albums().unwrap().is_empty());
    assert!(v.rename_album(QUICK, "x").is_err());
    assert!(v.delete_album(QUICK).is_err());
    assert!(v.create_album(Some(QUICK), "x", &[]).is_err());
    let (quick, _) = v.create_album(None, "Quick", &[]).unwrap();
    assert_eq!(quick.id, "quick-2");
    // Saved as an album, kept: one change.
    let (album, saved) = v.save_quick(None, "Picks", false).unwrap();
    assert_eq!(album.images, [id(1).hex(), id(3).hex()]);
    assert_eq!(saved.documents.len(), 1);
    assert_eq!(in_album(&v, "picks"), vec![id(1), id(3)]);
    assert_eq!(in_album(&v, QUICK).len(), 2);
    // Saved and emptied, one change undone whole.
    let (_, saved) = v.save_quick(Some("best"), "Best", true).unwrap();
    assert_eq!(saved.documents.len(), 2);
    assert!(in_album(&v, QUICK).is_empty());
    assert_eq!(in_album(&v, "best"), vec![id(1), id(3)]);
    assert!(v.save_quick(None, "Again", false).is_err(), "empty");
    v.revert(&saved).unwrap();
    assert!(v.album("best").unwrap().is_none());
    assert_eq!(in_album(&v, QUICK), vec![id(1), id(3)]);
    // Cleared, undone.
    let cleared = v.clear_quick().unwrap();
    assert!(in_album(&v, QUICK).is_empty());
    assert!(v.clear_quick().unwrap().is_empty(), "empty: no change");
    v.revert(&cleared).unwrap();
    assert_eq!(in_album(&v, QUICK).len(), 2);
}

/// A vault from before named quick collections (one `quick` document,
/// no name, no target written) reads as the first quick collection and
/// the target, its photos intact; nothing is rewritten to get there.
fn an_older_vault_s_quick_collection_is_the_first_and_the_target<S: Store>(s: S) {
    use crate::collections::{COLLECTIONS, QUICK, QUICK_TARGET, TARGET};
    let mut store = with_images(s, 3);
    let id = |n: u8| image(n).id;
    let legacy = serde_json::json!({ "kind": "quick", "images": [id(1).hex(), id(2).hex()] });
    store
        .set_document(COLLECTIONS, QUICK, Some(&legacy))
        .unwrap();
    let v = Vault::new(store);
    let quicks = v.quick_collections().unwrap();
    assert_eq!(quicks.len(), 1);
    assert_eq!(quicks[0].id, QUICK);
    assert_eq!(quicks[0].name, None, "the first one has no name yet");
    assert_eq!(quicks[0].images, [id(1).hex(), id(2).hex()]);
    assert_eq!(v.quick_target().unwrap(), QUICK);
    assert_eq!(v.quick_collection().unwrap(), [id(1).hex(), id(2).hex()]);
    assert_eq!(in_album(&v, QUICK), vec![id(1), id(2)]);
    // Read only: the documents are as they were.
    v.read(|store| {
        assert_eq!(store.document(COLLECTIONS, QUICK)?, Some(legacy.clone()));
        assert_eq!(store.document(QUICK_TARGET, TARGET)?, None);
        Ok(())
    })
    .unwrap();
    // B still goes to it; renaming keeps its photos.
    v.toggle_quick(&[id(3)]).unwrap();
    v.rename_quick(QUICK, "Keepers").unwrap();
    let first = &v.quick_collections().unwrap()[0];
    assert_eq!(first.name.as_deref(), Some("Keepers"));
    assert_eq!(first.images.len(), 3);
}

/// Named quick collections: made, renamed and forgotten, one
/// of them the target B puts photos in, each change one undoable step;
/// the first is never forgotten; forgetting the target makes the first
/// the target again in the same change.
fn quick_collections_are_named_with_a_target<S: Store>(s: S) {
    use crate::collections::QUICK;
    let v = Vault::new(with_images(s, 3));
    let id = |n: u8| image(n).id;
    let (picks, made) = v.create_quick(None, "Picks", &[id(1), id(1)]).unwrap();
    assert_eq!(picks.id, "picks");
    assert_eq!(picks.images, [id(1).hex()], "each photo once");
    assert!(v.create_quick(None, " picks ", &[]).is_err(), "name taken");
    assert!(v.create_quick(None, "  ", &[]).is_err(), "no name");
    assert!(
        v.create_quick(Some(QUICK), "X", &[]).is_err(),
        "the first's key"
    );
    let (maybe, _) = v.create_quick(Some("maybe"), "Maybe", &[]).unwrap();
    // Listed: the first one first, the others by name; never albums.
    let ids: Vec<String> = v
        .quick_collections()
        .unwrap()
        .into_iter()
        .map(|q| q.id)
        .collect();
    assert_eq!(ids, [QUICK, "maybe", "picks"]);
    assert!(v.albums().unwrap().is_empty());
    assert_eq!(in_album(&v, "picks"), vec![id(1)]);
    // The target: B goes there, the first one untouched.
    assert_eq!(v.quick_target().unwrap(), QUICK);
    let targeted = v.set_quick_target(&maybe.id).unwrap();
    assert!(
        v.set_quick_target(&maybe.id).unwrap().is_empty(),
        "same: no change"
    );
    assert!(v.set_quick_target("nope").is_err());
    let (added, _) = v.toggle_quick(&[id(2), id(3)]).unwrap();
    assert!(added);
    assert_eq!(in_album(&v, "maybe"), vec![id(2), id(3)]);
    assert!(in_album(&v, QUICK).is_empty());
    assert_eq!(v.quick_collection().unwrap(), [id(2).hex(), id(3).hex()]);
    // Add and remove on a named one; those in stay where they are.
    let add = v.add_to_quick(Some("picks"), &[id(3), id(1)]).unwrap();
    assert_eq!(in_album(&v, "picks"), vec![id(1), id(3)]);
    v.revert(&add).unwrap();
    assert_eq!(in_album(&v, "picks"), vec![id(1)]);
    v.replay(&add).unwrap();
    v.remove_from_quick(Some("picks"), &[id(1)]).unwrap();
    assert_eq!(in_album(&v, "picks"), vec![id(3)]);
    // Renamed: its photos and key kept; a name another has is refused.
    let renamed = v.rename_quick("picks", "Best").unwrap();
    assert!(v.rename_quick("maybe", "best").is_err());
    let best = v
        .quick_collections()
        .unwrap()
        .into_iter()
        .find(|q| q.id == "picks")
        .unwrap();
    assert_eq!(best.name.as_deref(), Some("Best"));
    assert_eq!(best.images, [id(3).hex()]);
    v.revert(&renamed).unwrap();
    // Forgotten: the target, so the first is the target again, in one
    // change undone whole.
    assert!(v.delete_quick(QUICK).is_err(), "the first stays");
    let gone = v.delete_quick("maybe").unwrap();
    assert_eq!(gone.documents.len(), 2);
    assert_eq!(v.quick_target().unwrap(), QUICK);
    assert!(in_album(&v, "maybe").is_empty());
    v.revert(&gone).unwrap();
    assert_eq!(v.quick_target().unwrap(), "maybe");
    assert_eq!(in_album(&v, "maybe"), vec![id(2), id(3)]);
    // Undo the target; a creation undone.
    v.revert(&targeted).unwrap();
    assert_eq!(v.quick_target().unwrap(), QUICK);
    assert!(!made.is_empty());
    let (_, later) = v.create_quick(None, "Later", &[]).unwrap();
    v.revert(&later).unwrap();
    assert!(
        v.quick_collections()
            .unwrap()
            .iter()
            .all(|q| q.id != "later")
    );
    // Saved as an album from a named one, emptied.
    let (album, _) = v
        .save_quick_from(Some("maybe"), None, "Kept", true)
        .unwrap();
    assert_eq!(album.images, [id(2).hex(), id(3).hex()]);
    assert!(in_album(&v, "maybe").is_empty());
    let named = v
        .quick_collections()
        .unwrap()
        .into_iter()
        .find(|q| q.id == "maybe")
        .unwrap();
    assert_eq!(named.name.as_deref(), Some("Maybe"), "its name kept");
}

/// A smart album's rule tree (`docs/design/library.md`, L6) compiles into
/// the one query a cursor opens with, whatever its nesting: each kind of
/// field and operator, `all`, `any` and `none` groups, an empty group.
fn smart_album_rules_select_in_one_query<S: Store>(s: S) {
    use crate::rules::Rule;
    let (v, ids, _) = library_fixture(s);
    v.create_album(Some("trip"), "Trip", &[ids[2], ids[4]])
        .unwrap();
    let pick = |n: &[usize]| n.iter().map(|&i| ids[i]).collect::<Vec<_>>();
    let run = |tree: serde_json::Value| {
        let rules = Rule::parse(&tree).unwrap();
        let q0 = v.reads().queries;
        let cursor = v
            .open_cursor(Query {
                rules: Some(rules),
                ..Query::default()
            })
            .unwrap();
        assert_eq!(v.reads().queries - q0, 1, "{tree}: one query");
        let got = v.cursor_ids(cursor.id, 0, 99).unwrap();
        v.close_cursor(cursor.id);
        got
    };
    let one = |field: &str, op: &str, value: serde_json::Value| {
        run(json!({"match": "all", "rules": [{"field": field, "op": op, "value": value}]}))
    };
    let shots = p_root().join("shots").display().to_string();
    assert_eq!(one("rating", ">=", json!(3)), pick(&[0, 1]));
    assert_eq!(
        one("rating", "=", json!(0)),
        pick(&[2, 3, 4]),
        "unrated is 0"
    );
    assert_eq!(one("rating", "between", json!([1, 3])), pick(&[0, 1]));
    assert_eq!(one("rating", "!=", json!(3)), pick(&[2, 3, 4]));
    assert_eq!(one("label", "has", json!("red")), pick(&[0, 2]));
    assert_eq!(one("label", "lacks", json!("red")), pick(&[1, 3, 4]));
    assert_eq!(one("tag", "has", json!("Été")), pick(&[0]));
    assert_eq!(one("flag", "is", json!("pick")), pick(&[1]));
    assert_eq!(one("flag", "is_not", json!("none")), pick(&[1]));
    assert_eq!(one("camera", "is", json!("Z 8")), pick(&[0, 1]));
    assert_eq!(
        one("camera", "contains", json!("z")),
        pick(&[0, 1]),
        "any case"
    );
    assert_eq!(one("camera", "is_not", json!("Z 8")), pick(&[2, 3, 4]));
    assert_eq!(one("lens", "is", json!("L2")), pick(&[2]));
    assert_eq!(one("file_type", "is", json!("nef")), pick(&[2]));
    assert_eq!(one("iso", ">", json!(0)), pick(&[]), "no ISO: no match");
    assert_eq!(one("folder", "in", json!(shots)), pick(&[0, 1, 3]));
    assert_eq!(one("folder", "not_in", json!(shots)), pick(&[2, 4]));
    assert_eq!(one("album", "in", json!("trip")), pick(&[2, 4]));
    assert_eq!(one("album", "not_in", json!("trip")), pick(&[0, 1, 3]));
    // Groups, nested.
    assert_eq!(
        run(json!({"match": "all", "rules": []})),
        pick(&[0, 1, 2, 3, 4])
    );
    assert_eq!(run(json!({"match": "any", "rules": []})), pick(&[]));
    assert_eq!(
        run(json!({"match": "any", "rules": [
            {"match": "all", "rules": [
                {"field": "camera", "op": "is", "value": "Z 8"},
                {"field": "flag", "op": "is", "value": "pick"},
            ]},
            {"field": "label", "op": "has", "value": "blue"},
        ]})),
        pick(&[1, 2])
    );
    assert_eq!(
        run(json!({"match": "all", "rules": [
            {"field": "folder", "op": "in", "value": shots},
            {"match": "none", "rules": [
                {"field": "rating", "op": ">=", "value": 3},
                {"match": "any", "rules": [
                    {"field": "file_type", "op": "is", "value": "jpg"},
                ]},
            ]},
        ]})),
        pick(&[3])
    );
}

/// A relative date (`within`) is kept relative and resolved against the
/// clock of each query: the same tree selects other photos on another
/// day, in one query, nested or in a smart album.
fn relative_dates_follow_the_query_s_clock<S: Store>(s: S) {
    use crate::capture::{Capture, day_start};
    use crate::rules::Rule;
    let v = Vault::new(with_images(s, 5));
    let ids: Vec<ImageId> = (1..=5).map(|i| image(i).id).collect();
    let at = |day: &str, hour: i64| (day_start(day).unwrap() + hour * 3600) as f64;
    let shot = |captured: f64| Capture {
        captured: Some(captured),
        ..Capture::default()
    };
    v.set_captures(
        &[
            (ids[0], shot(at("2024-06-15", 9))),
            (ids[1], shot(at("2024-06-14", 23))),
            (ids[2], shot(at("2024-06-02", 12))),
            (ids[3], shot(at("2024-01-01", 0))),
            (ids[4], shot(at("2023-12-31", 23))),
        ],
        None,
    )
    .unwrap();
    let pick = |n: &[usize]| n.iter().map(|&i| ids[i]).collect::<Vec<_>>();
    let run = |query: Query| {
        let q0 = v.reads().queries;
        let cursor = v.open_cursor(query).unwrap();
        assert_eq!(v.reads().queries - q0, 1, "one query");
        let got = v.cursor_ids(cursor.id, 0, 99).unwrap();
        v.close_cursor(cursor.id);
        got
    };
    let within = |value: serde_json::Value| {
        Rule::parse(&json!({"match": "all", "rules": [
            {"field": "captured", "op": "within", "value": value},
        ]}))
        .unwrap()
    };
    let on = |rules: Rule, day: &str| {
        run(Query {
            rules: Some(rules),
            now: Some(day_start(day).unwrap() + 15 * 3600),
            ..Query::default()
        })
    };
    let sorted = |n: &[usize]| {
        let mut p = pick(n);
        p.sort_by_key(super::ImageId::hex);
        p
    };
    assert_eq!(on(within(json!("today")), "2024-06-15"), sorted(&[0]));
    assert_eq!(on(within(json!("today")), "2024-06-14"), sorted(&[1]));
    let week = within(json!({"last": 1, "unit": "weeks"}));
    assert_eq!(on(week.clone(), "2024-06-15"), sorted(&[0, 1]));
    assert_eq!(on(week, "2024-06-21"), sorted(&[0]), "a week later");
    assert_eq!(
        on(within(json!({"last": 14, "unit": "days"})), "2024-06-15"),
        sorted(&[0, 1, 2])
    );
    assert_eq!(
        on(within(json!({"last": 1, "unit": "months"})), "2024-07-02"),
        sorted(&[0, 1]),
        "from June 3rd"
    );
    assert_eq!(
        on(within(json!({"last": 1, "unit": "months"})), "2024-07-01"),
        sorted(&[0, 1, 2]),
        "from June 2nd"
    );
    assert_eq!(
        on(within(json!("this_year")), "2024-06-15"),
        sorted(&[0, 1, 2, 3])
    );
    assert_eq!(on(within(json!("this_year")), "2023-12-31"), sorted(&[4]));
    // Nested, and negated.
    let tree = Rule::parse(&json!({"match": "any", "rules": [
        {"match": "none", "rules": [
            {"field": "captured", "op": "within", "value": "this_year"},
        ]},
        {"field": "captured", "op": "within", "value": "today"},
    ]}))
    .unwrap();
    assert_eq!(on(tree, "2024-06-15"), sorted(&[0, 4]));
    // Kept relative in a smart album: its count follows the clock.
    let today = within(json!("today"));
    v.create_smart_album(None, "Today", today.clone()).unwrap();
    let kept = v.album("today").unwrap().unwrap().rules.unwrap();
    assert_eq!(kept, today, "stored relative");
    let album = |day: &str| {
        run(Query {
            album: Some("today".into()),
            now: Some(day_start(day).unwrap()),
            ..Query::default()
        })
    };
    assert_eq!(album("2024-06-15"), sorted(&[0]));
    assert_eq!(album("2024-06-02"), sorted(&[2]));
}

/// A smart album is a collection of its own kind: a query naming it runs
/// its rules (one query, with the other terms), its count follows the
/// photos, its rules are set as one step undone and redone; photos are
/// never put in it, and rules that do not parse are refused.
fn smart_albums_scope_count_and_undo<S: Store>(s: S) {
    use crate::rules::{Match, Rule};
    let (v, ids, _) = library_fixture(s);
    let tree = |json: serde_json::Value| Rule::parse(&json).unwrap();
    let rated =
        tree(json!({"match": "all", "rules": [{"field": "rating", "op": ">=", "value": 3}]}));
    let (a, made) = v.create_smart_album(None, "Best", rated.clone()).unwrap();
    assert_eq!((a.id.as_str(), a.is_smart()), ("best", true));
    assert!(
        v.create_smart_album(None, "best", rated.clone()).is_err(),
        "names are unique"
    );
    assert_eq!(in_album(&v, "best"), vec![ids[0], ids[1]]);
    let q0 = v.reads().queries;
    let c = v
        .open_cursor(Query {
            album: Some("best".into()),
            cameras: vec!["Z 8".into()],
            flags: vec!["pick".into()],
            ..Query::default()
        })
        .unwrap();
    assert_eq!(v.reads().queries - q0, 1, "one query");
    assert_eq!(v.cursor_ids(c.id, 0, 9).unwrap(), vec![ids[1]]);
    v.close_cursor(c.id);
    let facets = v
        .facets(
            &Query {
                album: Some("best".into()),
                ..Query::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(facets.count("rating", "3"), 2, "{facets:?}");
    let best = |v: &Vault<S>| {
        v.albums()
            .unwrap()
            .into_iter()
            .find(|a| a.id == "best")
            .unwrap()
    };
    assert_eq!(best(&v).count, Some(2));
    // Named in the search text, the smart album is written out as its
    // rules: `collection:best` selects its photos, negated the others.
    let searched = |text: &str| {
        let c = v
            .open_cursor(Query {
                rules: Some(crate::rules::parse_text(text).unwrap()),
                ..Query::default()
            })
            .unwrap();
        let found = v.cursor_ids(c.id, 0, 100).unwrap();
        v.close_cursor(c.id);
        found
    };
    assert_eq!(searched("collection:best"), vec![ids[0], ids[1]]);
    assert!(
        !searched("-collection:best")
            .iter()
            .any(|i| *i == ids[0] || *i == ids[1])
    );
    // The count follows the photos.
    v.apply(&[Command::set(ids[4], RATING, json!(5))], "user", None, 1)
        .unwrap();
    assert_eq!(best(&v).count, Some(3));
    // Rules set as one step, undone and redone.
    let red =
        tree(json!({"match": "any", "rules": [{"field": "label", "op": "has", "value": "red"}]}));
    let set = v.set_album_rules("best", red.clone()).unwrap();
    assert_eq!(set.documents.len(), 1);
    assert!(v.set_album_rules("best", red.clone()).unwrap().is_empty());
    assert_eq!(in_album(&v, "best"), vec![ids[0], ids[2]]);
    v.revert(&set).unwrap();
    assert_eq!(best(&v).rules, Some(rated.clone()));
    assert_eq!(in_album(&v, "best"), vec![ids[0], ids[1], ids[4]]);
    v.replay(&set).unwrap();
    assert_eq!(best(&v).rules, Some(red));
    // Photos are never put in a smart album; a plain album takes no rules.
    assert!(
        v.add_to_album("best", &[ids[3]])
            .unwrap_err()
            .contains("smart")
    );
    assert!(v.remove_from_album("best", &[ids[0]]).is_err());
    v.create_album(Some("trip"), "Trip", &[]).unwrap();
    let empty = Rule::group(Match::All, Vec::new());
    assert!(v.set_album_rules("trip", empty.clone()).is_err());
    assert!(v.set_album_rules("nope", empty).is_err());
    // Rules a hand wrote wrong: refused when run, with the reason.
    let store_doc = json!({"kind": "smart", "name": "Bad", "rules":
        {"match": "all", "rules": [{"field": "colour", "op": "is", "value": "red"}]}});
    v.transaction(|s| s.set_document(crate::collections::COLLECTIONS, "bad", Some(&store_doc)))
        .unwrap();
    let e = v
        .open_cursor(Query {
            album: Some("bad".into()),
            ..Query::default()
        })
        .unwrap_err();
    assert!(e.contains("unknown field `colour`"), "{e}");
    // Undoing back to the album's making forgets it.
    v.revert(&set).unwrap();
    v.revert(&made).unwrap();
    assert!(v.album("best").unwrap().is_none());
}

/// Album sets (`docs/design/library.md`, L6): a set holds albums, smart
/// albums and sets; a query on it selects the union of its members',
/// nested sets included, in one query, and an `album` rule naming it
/// does the same; moving in and out is one change undone; a set never
/// holds itself; deleting it moves its members up, or forgets them when
/// asked.
fn album_sets_nest_scope_the_union_and_move<S: Store>(s: S) {
    use crate::rules::Rule;
    let (v, ids, _) = library_fixture(s);
    let sorted = |mut list: Vec<ImageId>| {
        list.sort();
        list
    };
    let pick = |n: &[usize]| sorted(n.iter().map(|&i| ids[i]).collect());
    v.create_album(Some("trip"), "Trip", &[ids[2], ids[4]])
        .unwrap();
    v.create_album(Some("home"), "Home", &[ids[3], ids[4]])
        .unwrap();
    let rated = Rule::parse(
        &json!({"match": "all", "rules": [{"field": "rating", "op": ">=", "value": 3}]}),
    )
    .unwrap();
    v.create_smart_album(Some("best"), "Best", rated).unwrap();
    let (outer, made) = v.create_set(None, "Travel", None).unwrap();
    assert_eq!((outer.id.as_str(), outer.is_set()), ("travel", true));
    assert!(in_album(&v, "travel").is_empty(), "an empty set: nothing");
    let (inner, _) = v
        .create_set(Some("inner"), "Inner", Some("travel"))
        .unwrap();
    assert_eq!(inner.set.as_deref(), Some("travel"));
    assert!(
        v.create_set(None, "travel", None).is_err(),
        "names are unique"
    );
    assert!(
        v.create_set(None, "X", Some("trip")).is_err(),
        "an album is no set"
    );
    // Moved in: the union, nested sets included, in one query.
    let moved = v.move_collection("trip", Some("inner")).unwrap();
    v.move_collection("best", Some("travel")).unwrap();
    let q0 = v.reads().queries;
    assert_eq!(sorted(in_album(&v, "travel")), pick(&[0, 1, 2, 4]));
    assert_eq!(v.reads().queries - q0, 1, "one query");
    assert_eq!(sorted(in_album(&v, "inner")), pick(&[2, 4]));
    let count = |v: &Vault<S>, id: &str| {
        v.albums()
            .unwrap()
            .into_iter()
            .find(|a| a.id == id)
            .and_then(|a| a.count)
    };
    assert_eq!(count(&v, "travel"), Some(4));
    // A set as a rule's value: its union, or none of it.
    let rule = |op: &str| {
        let rules = Rule::parse(
            &json!({"match": "all", "rules": [{"field": "album", "op": op, "value": "inner"}]}),
        )
        .unwrap();
        let c = v
            .open_cursor(Query {
                rules: Some(rules),
                ..Query::default()
            })
            .unwrap();
        let got = v.cursor_ids(c.id, 0, 99).unwrap();
        v.close_cursor(c.id);
        sorted(got)
    };
    assert_eq!(rule("in"), pick(&[2, 4]));
    assert_eq!(rule("not_in"), pick(&[0, 1, 3]));
    // A set never inside itself, nor below itself.
    let own = v.move_collection("travel", Some("travel")).unwrap_err();
    assert!(own.contains("cannot hold itself"), "{own}");
    let below = v.move_collection("travel", Some("inner")).unwrap_err();
    assert!(below.contains("cannot hold itself"), "{below}");
    assert!(
        v.move_collection("home", Some("trip")).is_err(),
        "not a set"
    );
    // Moved out, undone, redone.
    let out = v.move_collection("trip", None).unwrap();
    assert!(in_album(&v, "inner").is_empty());
    v.revert(&out).unwrap();
    assert_eq!(sorted(in_album(&v, "inner")), pick(&[2, 4]));
    v.replay(&out).unwrap();
    assert_eq!(v.album("trip").unwrap().unwrap().set, None);
    v.revert(&out).unwrap();
    assert_eq!(moved.documents.len(), 1, "one document per move");
    // Deleted: its members move up into the set it was in.
    let gone = v.delete_album("inner").unwrap();
    assert!(v.album("inner").unwrap().is_none());
    assert_eq!(
        v.album("trip").unwrap().unwrap().set.as_deref(),
        Some("travel")
    );
    assert_eq!(sorted(in_album(&v, "travel")), pick(&[0, 1, 2, 4]));
    v.revert(&gone).unwrap();
    assert_eq!(
        v.album("trip").unwrap().unwrap().set.as_deref(),
        Some("inner")
    );
    // Deleted with its members, the sets below with theirs; undone whole.
    let all = v.delete_collection("travel", true).unwrap();
    for id in ["travel", "inner", "trip", "best"] {
        assert!(v.album(id).unwrap().is_none(), "{id} forgotten");
    }
    assert!(v.album("home").unwrap().is_some(), "outside: kept");
    v.revert(&all).unwrap();
    assert_eq!(sorted(in_album(&v, "travel")), pick(&[0, 1, 2, 4]));
    // Photos never go into a set.
    assert!(v.add_to_album("travel", &[ids[0]]).is_err());
    let _ = made;
}

/// Photos turned left, right and back (L9): one audited step, which the
/// vault's revert undoes; a reset of an unturned photo is no change.
fn a_rotation_turns_resets_and_undoes<S: Store>(s: S) {
    use crate::rotation::{ROTATION, Turn, quarter_turns};
    let v = Vault::new(with_images(s, 2));
    let (a, b) = (image(1).id, image(2).id);
    let turns = |v: &Vault<S>, id: &ImageId| {
        let rows = v.fields_of(&[*id], &[ROTATION]).unwrap();
        quarter_turns(rows[0].get(ROTATION))
    };
    let step = v.rotate(&[a, b], Turn::Right, "user", 5).unwrap();
    assert_eq!(step.images.len(), 2);
    assert_eq!((turns(&v, &a), turns(&v, &b)), (1, 1));
    v.rotate(&[a], Turn::Left, "user", 6).unwrap();
    v.rotate(&[a, a], Turn::Left, "user", 7).unwrap();
    assert_eq!(
        turns(&v, &a),
        3,
        "named twice, turned once; left of upright is three quarters clockwise"
    );
    let reset = v.rotate(&[b], Turn::Reset, "user", 9).unwrap();
    assert_eq!(turns(&v, &b), 0);
    assert!(
        v.rotate(&[b], Turn::Reset, "user", 10).unwrap().is_empty(),
        "an unturned photo is left out"
    );
    v.revert(&reset).unwrap();
    assert_eq!(turns(&v, &b), 1, "undone: turned again");
    let audit = v.audit(&b).unwrap();
    assert!(audit.iter().any(|e| e.field == ROTATION && e.who == "user"));
    assert!(v.rotate(&[image(9).id], Turn::Right, "user", 11).is_err());
}

/// A group edit (L13): a field set on three photos with mixed values,
/// the others kept; keywords added and a branch taken off across them;
/// one audited step, undone and done again.
fn a_group_edit_is_one_step_mixed_fields_kept<S: Store>(s: S) {
    use crate::meta::{CREATOR, TITLE, commands};
    use serde_json::Value;
    let mut s = with_images(s, 3);
    let ids: Vec<ImageId> = (1..=3).map(|i| image(i).id).collect();
    for (id, title) in ids.iter().zip(["a", "b", "c"]) {
        s.set_field(id, TITLE, Some(&json!(title))).unwrap();
    }
    s.set_field(&ids[0], TAGS, Some(&json!(["Animals|Dog", "sea"])))
        .unwrap();
    let v = Vault::new(s);
    let read = |v: &Vault<S>, field: &str| -> Vec<Option<Value>> {
        v.fields_of(&ids, &[field])
            .unwrap()
            .into_iter()
            .map(|f| f.get(field).cloned())
            .collect()
    };
    let tags_now = |id: &ImageId| {
        v.fields_of(&[*id], &[TAGS]).unwrap()[0]
            .get(TAGS)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(String::from)
            .collect::<Vec<_>>()
    };
    let mut set = serde_json::Map::new();
    set.insert(CREATOR.into(), json!("Ann"));
    let edit = commands(
        &ids,
        &set,
        &["Trips|2026".to_string()],
        &["Animals".to_string()],
        &crate::meta::Labels::default(),
        &tags_now,
    )
    .unwrap();
    let step = v.set_meta(&edit, "user", 5).unwrap();
    assert_eq!(step.images.len(), 3, "one step over the three photos");
    assert_eq!(read(&v, CREATOR), vec![Some(json!("Ann")); 3]);
    assert_eq!(
        read(&v, TITLE),
        vec![Some(json!("a")), Some(json!("b")), Some(json!("c"))],
        "a mixed field not named keeps each photo's value"
    );
    assert_eq!(tags_now(&ids[0]), vec!["Trips|2026", "sea"]);
    assert_eq!(tags_now(&ids[2]), vec!["Trips|2026"]);
    v.revert(&step).unwrap();
    assert_eq!(read(&v, CREATOR), vec![None; 3], "undone");
    assert_eq!(tags_now(&ids[0]), vec!["Animals|Dog", "sea"]);
    assert!(tags_now(&ids[1]).is_empty());
    v.replay(&step).unwrap();
    assert_eq!(read(&v, CREATOR), vec![Some(json!("Ann")); 3], "redone");
    assert!(
        v.set_meta(&edit, "user", 6).unwrap().is_empty(),
        "the same edit again changes nothing"
    );
    assert!(v.audit(&ids[1]).unwrap().iter().any(|e| e.field == CREATOR));
}

/// The position (L13): a file's position is written only where the photo
/// has none, a group edit sets or clears it as one step (checked in
/// range), and `gps:yes` / `gps:no` select in one query.
fn a_position_is_read_once_edited_searched_and_undone<S: Store>(s: S) {
    use crate::capture::{Capture, Position};
    use crate::meta::{Labels, commands};
    let v = Vault::new(with_images(s, 3));
    let ids: Vec<ImageId> = (1..=3).map(|i| image(i).id).collect();
    let lyon = Position::checked(45.764, 4.8357, Some(170.0)).unwrap();
    let read = Capture {
        model: Some("Z 8".into()),
        gps: Some(lyon),
        ..Capture::default()
    };
    v.set_captures(&[(ids[0], read.clone())], None).unwrap();
    assert_eq!(v.positions_of(&ids).unwrap(), vec![Some(lyon), None, None]);
    let searched = |text: &str| {
        let c = v
            .open_cursor(Query {
                rules: Some(crate::rules::parse_text(text).unwrap()),
                ..Query::default()
            })
            .unwrap();
        let mut found = v.cursor_ids(c.id, 0, 100).unwrap();
        v.close_cursor(c.id);
        found.sort();
        found
    };
    let mut others = vec![ids[1], ids[2]];
    others.sort();
    assert_eq!(searched("gps:yes"), vec![ids[0]]);
    assert_eq!(searched("gps:no"), others);
    // A group edit on all three, as one step.
    let none = |_: &ImageId| Vec::new();
    let mut set = serde_json::Map::new();
    set.insert("gps".into(), json!({ "lat": -33.8568, "lon": 151.2153 }));
    let edit = commands(&ids, &set, &[], &[], &Labels::default(), &none).unwrap();
    let step = v.set_meta(&edit, "user", 5).unwrap();
    assert_eq!(step.images.len(), 3, "one step over the three photos");
    let sydney = Position::checked(-33.8568, 151.2153, None).unwrap();
    assert_eq!(v.positions_of(&ids).unwrap(), vec![Some(sydney); 3]);
    assert_eq!(searched("gps:no"), Vec::<ImageId>::new());
    // A file read again never overwrites an edit.
    v.set_captures(&[(ids[0], read)], None).unwrap();
    assert_eq!(v.positions_of(&ids[..1]).unwrap(), vec![Some(sydney)]);
    v.revert(&step).unwrap();
    assert_eq!(v.positions_of(&ids).unwrap(), vec![Some(lyon), None, None]);
    // Cleared as one, and out of range refused with the reason.
    let mut clear = serde_json::Map::new();
    clear.insert("gps".into(), serde_json::Value::Null);
    let edit = commands(&ids[..1], &clear, &[], &[], &Labels::default(), &none).unwrap();
    v.set_meta(&edit, "user", 6).unwrap();
    assert_eq!(v.positions_of(&ids[..1]).unwrap(), vec![None]);
    let mut far = serde_json::Map::new();
    far.insert("gps".into(), json!({ "lat": 95.0, "lon": 4.0 }));
    let edit = commands(&ids[..1], &far, &[], &[], &Labels::default(), &none).unwrap();
    let refused = v.set_meta(&edit, "user", 7).unwrap_err();
    assert!(refused.contains("gps_lat"), "{refused}");
    let mut half = serde_json::Map::new();
    half.insert("gps".into(), json!({ "lat": 45.0 }));
    assert!(commands(&ids[..1], &half, &[], &[], &Labels::default(), &none).is_err());
}

/// Hierarchical keywords (L12): a branch filters its path and those
/// below it in one query; a rename and a merge move a branch on every
/// photo in one audited step, which the vault's revert undoes.
fn keyword_branches_filter_rename_merge_and_undo<S: Store>(s: S) {
    let mut s = with_images(s, 4);
    let ids: Vec<ImageId> = (1..=4).map(|i| image(i).id).collect();
    s.set_field(&ids[0], TAGS, Some(&json!(["Animals|Dog", "sea"])))
        .unwrap();
    s.set_field(&ids[1], TAGS, Some(&json!(["Animals|Cat"])))
        .unwrap();
    s.set_field(&ids[2], TAGS, Some(&json!(["Animals"])))
        .unwrap();
    s.set_field(&ids[3], TAGS, Some(&json!(["Animalsx", "Pets|Dog"])))
        .unwrap();
    let branch = |s: &S, b: &[&str]| {
        s.select(&Query {
            keywords: b.iter().map(|k| (*k).to_string()).collect(),
            ..Query::default()
        })
        .unwrap()
    };
    assert_eq!(
        branch(&s, &["Animals"]),
        vec![ids[0], ids[1], ids[2]],
        "the path and below, not a name that starts the same"
    );
    assert_eq!(branch(&s, &["Animals|Dog"]), vec![ids[0]]);
    assert_eq!(
        branch(&s, &["Animals", "sea"]),
        vec![ids[0]],
        "every branch"
    );
    assert!(branch(&s, &["Dog"]).is_empty(), "a level is not a branch");
    let v = Vault::new(s);
    let tags =
        |v: &Vault<S>, id: &ImageId| v.fields_of(&[*id], &[TAGS]).unwrap()[0].get(TAGS).cloned();

    // A rename onto a keyword that exists is a merge: refused.
    assert!(
        v.rename_keyword("Animals|Dog", "Pets|Dog", "user", 1)
            .is_err()
    );
    assert!(v.rename_keyword("Nothing", "Else", "user", 1).is_err());
    assert!(
        v.rename_keyword("Animals", "Animals|All", "user", 1)
            .is_err()
    );
    let renamed = v.rename_keyword("Animals", " Fauna ", "user", 2).unwrap();
    assert_eq!(renamed.photos, 3);
    assert_eq!(tags(&v, &ids[0]), Some(json!(["Fauna|Dog", "sea"])));
    assert_eq!(tags(&v, &ids[2]), Some(json!(["Fauna"])));
    assert_eq!(
        tags(&v, &ids[3]),
        Some(json!(["Animalsx", "Pets|Dog"])),
        "untouched"
    );
    assert!(
        v.audit(&ids[1])
            .unwrap()
            .iter()
            .any(|e| e.field == TAGS && e.who == "user")
    );

    // A merge needs its target; what both carry becomes one.
    assert!(v.merge_keyword("Fauna|Cat", "Nowhere", "user", 3).is_err());
    let merged = v.merge_keyword("Fauna|Dog", "Pets|Dog", "user", 3).unwrap();
    assert_eq!(merged.photos, 1);
    assert_eq!(tags(&v, &ids[0]), Some(json!(["Pets|Dog", "sea"])));
    v.revert(&merged.changes).unwrap();
    assert_eq!(
        tags(&v, &ids[0]),
        Some(json!(["Fauna|Dog", "sea"])),
        "undone"
    );
    v.replay(&merged.changes).unwrap();
    assert_eq!(
        tags(&v, &ids[0]),
        Some(json!(["Pets|Dog", "sea"])),
        "redone"
    );
    v.revert(&merged.changes).unwrap();
    v.revert(&renamed.changes).unwrap();
    assert_eq!(tags(&v, &ids[0]), Some(json!(["Animals|Dog", "sea"])));
    assert_eq!(tags(&v, &ids[1]), Some(json!(["Animals|Cat"])));
}

/// Keyword synonyms (L12, L-C7 C): a photo is found under its keywords'
/// synonyms (`tag:`, `keyword:`, a word, a smart album's rule and the
/// facets alike); setting them is one step the vault's revert undoes,
/// and a rename carries them along.
fn a_keyword_is_found_under_its_synonyms<S: Store>(s: S) {
    use crate::keywords::SYNONYMS_NS;
    let mut s = with_images(s, 3);
    let ids: Vec<ImageId> = (1..=3).map(|i| image(i).id).collect();
    s.set_field(&ids[0], TAGS, Some(&json!(["Animals|Dog"])))
        .unwrap();
    s.set_field(&ids[1], TAGS, Some(&json!(["Animals|Dog|Puppy"])))
        .unwrap();
    s.set_field(&ids[2], TAGS, Some(&json!(["hounds", "Cats"])))
        .unwrap();
    let v = Vault::new(s);
    let typed = |v: &Vault<S>, text: &str| {
        let rules = crate::rules::parse_text(text).unwrap();
        v.read(|s| {
            s.select(&Query {
                rules: Some(rules),
                ..Query::default()
            })
        })
        .unwrap()
    };
    assert_eq!(
        typed(&v, "tag:hound"),
        Vec::<ImageId>::new(),
        "no synonym yet"
    );

    let (kept, set) = v
        .set_keyword_synonyms(
            "Animals|Dog",
            &[" hound ".into(), "Hound".into(), String::new()],
        )
        .unwrap();
    assert_eq!(kept, ["hound"], "trimmed, one of each");
    assert!(
        v.set_keyword_synonyms("Animals|Dog", &["a|b".into()])
            .is_err(),
        "a synonym is no path"
    );
    assert!(
        v.set_keyword_synonyms("Animals|Dog", &["dog".into()])
            .is_err(),
        "nor the keyword's own name"
    );
    assert_eq!(typed(&v, "tag:hound"), vec![ids[0]], "the tag itself");
    assert_eq!(typed(&v, "tag:HOUND"), vec![ids[0]], "whatever its case");
    assert_eq!(
        typed(&v, "keyword:hound"),
        vec![ids[0], ids[1]],
        "the branch, below it too"
    );
    assert_eq!(
        typed(&v, "hound"),
        vec![ids[0], ids[1], ids[2]],
        "a word: the tags holding it and the synonyms"
    );
    assert_eq!(
        typed(&v, "-tag:hound"),
        vec![ids[1], ids[2]],
        "kept out too"
    );
    let plain = v
        .read(|s| {
            s.select(&Query {
                tags: vec!["hound".into()],
                ..Query::default()
            })
        })
        .unwrap();
    assert_eq!(plain, vec![ids[0]], "a query's own tags");
    let counted = v
        .facets(
            &Query {
                keywords: vec!["hound".into()],
                ..Query::default()
            },
            None,
        )
        .unwrap();
    assert_eq!(
        counted.count("rating", "0"),
        2,
        "the facets count the same photos: {counted:?}"
    );

    v.revert(&set).unwrap();
    assert!(typed(&v, "tag:hound").is_empty(), "undone");
    assert!(v.keyword_synonyms().unwrap().is_empty());
    v.replay(&set).unwrap();
    assert_eq!(typed(&v, "tag:hound"), vec![ids[0]], "redone");

    // A rename carries the synonyms; its undo brings them back.
    let renamed = v.rename_keyword("Animals", "Fauna", "user", 1).unwrap();
    assert_eq!(
        v.keyword_synonyms().unwrap(),
        [("Fauna|Dog".to_string(), vec!["hound".to_string()])].into()
    );
    assert_eq!(typed(&v, "tag:hound"), vec![ids[0]]);
    v.revert(&renamed.changes).unwrap();
    assert!(
        v.library_document("keywords/synonyms", "Animals|Dog")
            .unwrap()
            .is_some()
    );
    assert_eq!(
        v.read(|s| s.document(SYNONYMS_NS, "Fauna|Dog")).unwrap(),
        None
    );

    // No synonym left: the document goes.
    let (_, cleared) = v.set_keyword_synonyms("Animals|Dog", &[]).unwrap();
    assert!(!cleared.is_empty());
    assert!(typed(&v, "tag:hound").is_empty());
}

/// A keyword keeps its identity through a rename (L12): the photos, the
/// smart albums' rules (nested too), the metadata templates and the
/// pinned and recent filters all name the new path after it, so a saved
/// filter or a smart album still selects the same photos; one step, which
/// undo takes back whole. A library from before (references naming the
/// old path, no other record) needs nothing more: the move rewrites what
/// it finds.
fn a_rename_carries_every_reference_to_the_keyword<S: Store>(s: S) {
    use crate::collections::COLLECTIONS;
    use crate::keywords::{FILTERS_KEY, FILTERS_NS};
    let mut s = with_images(s, 3);
    let ids: Vec<ImageId> = (1..=3).map(|i| image(i).id).collect();
    s.set_field(&ids[0], TAGS, Some(&json!(["Animals|Dog", "sea"])))
        .unwrap();
    s.set_field(&ids[1], TAGS, Some(&json!(["Animals|Cat"])))
        .unwrap();
    s.set_field(&ids[2], TAGS, Some(&json!(["Places"])))
        .unwrap();
    let smart = json!({ "kind": "smart", "name": "Dogs", "rules": { "match": "all", "rules": [
        { "match": "any", "rules": [
            { "field": "tag", "op": "has", "value": "Animals|Dog" },
            { "field": "keyword", "op": "has", "value": "Animals|Cat" },
        ] },
    ] } });
    s.set_document(COLLECTIONS, "dogs", Some(&smart)).unwrap();
    let album = json!({ "kind": "album", "name": "Animals|Dog", "images": [ids[2].hex()] });
    s.set_document(COLLECTIONS, "plain", Some(&album)).unwrap();
    let templates = json!({ "templates": [
        { "name": "Zoo", "fields": {}, "keywords": ["Animals|Dog", "Zoo"] },
    ] });
    s.set_document("library/meta", "templates", Some(&templates))
        .unwrap();
    let filters = json!({
        "recent": [ { "tags": ["Animals|Dog"] }, { "text": "rating:>=0 keyword:Animals" } ],
        "pinned": [ { "tags": ["Places"] } ],
    });
    s.set_document(FILTERS_NS, FILTERS_KEY, Some(&filters))
        .unwrap();
    let v = Vault::new(s);
    let album_photos = |v: &Vault<S>, id: &str| {
        v.read(|s| {
            s.select(&Query {
                album: Some(id.into()),
                ..Query::default()
            })
        })
        .unwrap()
    };
    let doc = |v: &Vault<S>, ns: &str, key: &str| v.read(|s| s.document(ns, key)).unwrap();
    assert_eq!(album_photos(&v, "dogs"), vec![ids[0], ids[1]]);

    let renamed = v.rename_keyword("Animals", "Fauna", "user", 1).unwrap();
    assert_eq!(renamed.photos, 2, "every photo keeps its keyword, renamed");
    assert_eq!(
        album_photos(&v, "dogs"),
        vec![ids[0], ids[1]],
        "the smart album still selects them"
    );
    let rules = &doc(&v, COLLECTIONS, "dogs").unwrap()["rules"]["rules"][0]["rules"];
    assert_eq!(rules[0]["value"], "Fauna|Dog");
    assert_eq!(rules[1]["value"], "Fauna|Cat");
    assert_eq!(
        doc(&v, COLLECTIONS, "plain"),
        Some(album),
        "a plain album names no keyword"
    );
    assert_eq!(
        doc(&v, "library/meta", "templates").unwrap()["templates"][0]["keywords"],
        json!(["Fauna|Dog", "Zoo"])
    );
    let history = doc(&v, FILTERS_NS, FILTERS_KEY).unwrap();
    assert_eq!(history["recent"][0]["tags"], json!(["Fauna|Dog"]));
    assert_eq!(history["pinned"][0]["tags"], json!(["Places"]));
    let text = history["recent"][1]["text"].as_str().unwrap();
    assert!(text.contains("keyword:Fauna"), "{text}");
    // The saved filter still matches the renamed photos.
    let saved = v
        .read(|s| {
            s.select(&Query {
                tags: vec![history["recent"][0]["tags"][0].as_str().unwrap().into()],
                ..Query::default()
            })
        })
        .unwrap();
    assert_eq!(saved, vec![ids[0]]);
    let typed = crate::rules::parse_text(text).unwrap();
    let saved = v
        .read(|s| {
            s.select(&Query {
                rules: Some(typed),
                ..Query::default()
            })
        })
        .unwrap();
    assert_eq!(saved, vec![ids[0], ids[1]]);

    // One step: undo takes every reference back with the photos.
    v.revert(&renamed.changes).unwrap();
    assert_eq!(doc(&v, COLLECTIONS, "dogs"), Some(smart));
    assert_eq!(doc(&v, "library/meta", "templates"), Some(templates));
    assert_eq!(doc(&v, FILTERS_NS, FILTERS_KEY), Some(filters));
    assert_eq!(album_photos(&v, "dogs"), vec![ids[0], ids[1]]);
    v.replay(&renamed.changes).unwrap();
    assert_eq!(
        doc(&v, "library/meta", "templates").unwrap()["templates"][0]["keywords"],
        json!(["Fauna|Dog", "Zoo"]),
        "redone"
    );

    // A merge rewrites them too, one of each kept.
    let merged = v
        .merge_keyword("Fauna|Cat", "Fauna|Dog", "user", 2)
        .unwrap();
    assert_eq!(merged.photos, 1);
    let rules = &doc(&v, COLLECTIONS, "dogs").unwrap()["rules"]["rules"][0]["rules"];
    assert_eq!(rules[1]["value"], "Fauna|Dog");
    assert_eq!(album_photos(&v, "dogs"), vec![ids[0], ids[1]]);
}

/// "Duplicate" (L10): a copy of the newest head's edit, or of no edit,
/// kept as a new head beside the others; the counts follow.
fn a_duplicate_is_a_new_head_beside_its_source<S: Store>(s: S) {
    use crate::versions::{DUPLICATE_KEY, DuplicateFrom, Version};
    let v = Vault::new(with_images(s, 2));
    let (a, b) = (image(1).id, image(2).id);
    // A never edited photo: its copy is a first edit with no modules.
    let first = v.duplicate(&b, DuplicateFrom::Current, "user", 1).unwrap();
    assert!(first.parents.is_empty());
    assert_eq!(first.edit[DUPLICATE_KEY], 1);
    let base = Version::new(a, Vec::new(), json!({ "exposure": 1 }), "user", 2);
    v.add_version(&base).unwrap();
    let step = Version::new(a, vec![base.id], json!({ "exposure": 2 }), "user", 3);
    v.add_version(&step).unwrap();
    let copy = v.duplicate(&a, DuplicateFrom::Current, "user", 4).unwrap();
    assert_eq!(
        copy.parents,
        vec![base.id],
        "beside its source, same history"
    );
    assert_eq!(copy.edit["exposure"], 2);
    assert_eq!(copy.label.as_deref(), Some("Duplicate"));
    let heads: Vec<_> = v.heads(&a).unwrap().iter().map(|h| h.id).collect();
    assert_eq!(heads, vec![step.id, copy.id], "the source stays a head");
    // The copy is now the newest head: a copy of it is a third head.
    let again = v.duplicate(&a, DuplicateFrom::Current, "user", 5).unwrap();
    assert_ne!(again.id, copy.id);
    assert_eq!(again.edit["exposure"], 2);
    let virgin = v.duplicate(&a, DuplicateFrom::Original, "user", 6).unwrap();
    assert!(virgin.parents.is_empty());
    assert!(virgin.edit.get("exposure").is_none(), "no edit");
    assert_eq!(v.heads(&a).unwrap().len(), 4);
    let counts = v.head_counts().unwrap();
    assert_eq!(counts.get(&a), Some(&4));
    assert_eq!(counts.get(&b), Some(&1));
    assert!(
        v.duplicate(&image(9).id, DuplicateFrom::Current, "user", 7)
            .is_err()
    );
}

/// The versions strip and "Remove Version…" (L10): a head picked as the
/// current version is what an edit opens; a copy removed takes its own
/// line with it, the shared history stays, and undo brings it back.
fn a_copy_is_picked_as_current_removed_and_brought_back<S: Store>(s: S) {
    use crate::copies::CURRENT_VERSION;
    use crate::versions::{DuplicateFrom, Version};
    let v = Vault::new(with_images(s, 1));
    let a = image(1).id;
    let base = Version::new(a, Vec::new(), json!({ "exposure": 1 }), "user", 2);
    v.add_version(&base).unwrap();
    let copy = v.duplicate(&a, DuplicateFrom::Current, "user", 3).unwrap();
    // The copy edited once: its line is two versions long.
    let edited = Version::new(a, vec![copy.id], json!({ "exposure": 3 }), "user", 4);
    v.add_version(&edited).unwrap();
    let heads = v.heads_of(&a).unwrap();
    assert_eq!(
        heads
            .iter()
            .map(|h| (h.number, h.current))
            .collect::<Vec<_>>(),
        vec![(1, false), (2, true)],
        "the newest head is current until one is picked"
    );
    assert_eq!(v.current_head(&a).unwrap().unwrap().id, edited.id);
    // Picked: the first version is current, an edit opens it.
    let switched = v.switch_version(&a, &base.id, "user", 5).unwrap();
    assert_eq!(switched.images.len(), 1);
    assert_eq!(v.current_head(&a).unwrap().unwrap().id, base.id);
    let (session, head) = crate::EditSession::open(&v, a).unwrap();
    assert_eq!(head.unwrap().id, base.id);
    assert_eq!(session.head(), Some(base.id));
    assert!(v.heads_of(&a).unwrap()[0].current);
    assert!(
        v.switch_version(&a, &copy.id, "user", 6).is_err(),
        "a version continued since is no head"
    );
    // Undo of the switch: the newest is current again.
    v.revert(&switched).unwrap();
    assert_eq!(v.current_head(&a).unwrap().unwrap().id, edited.id);
    // Removing the copy: its two versions go, the base stays.
    v.switch_version(&a, &edited.id, "user", 7).unwrap();
    let (removed, count) = v.remove_head(&a, &edited.id, "user", 8).unwrap();
    assert_eq!(count, 2, "the copy and its edit");
    let left: Vec<_> = v.versions(&a).unwrap().iter().map(|x| x.id).collect();
    assert_eq!(left, vec![base.id]);
    let rows = v.rows(&a).unwrap().unwrap();
    assert!(
        !rows.fields.contains_key(CURRENT_VERSION),
        "the pick goes too"
    );
    assert!(
        v.remove_head(&a, &base.id, "user", 9).is_err(),
        "a photo keeps one version"
    );
    // Undo brings the copy back, current again.
    v.revert(&removed).unwrap();
    assert_eq!(v.versions(&a).unwrap().len(), 3);
    assert_eq!(v.current_head(&a).unwrap().unwrap().id, edited.id);
    v.replay(&removed).unwrap();
    assert_eq!(v.versions(&a).unwrap().len(), 1);
}

fn promises_are_created_progressed_settled_and_listed<S: Store>(store: S) {
    use crate::promises::{DONE, Filter, PROGRESS, State};

    let bus = Arc::new(Bus::new());
    let v = Vault::new(store).with_bus(bus.clone());
    let a = v
        .create_promise(
            "import",
            "import-{id}",
            "Import 3 photos",
            json!({ "paths": ["/a"] }),
            10,
        )
        .unwrap();
    let b = v
        .create_promise("export", "export-1", "Export 1 photo", json!(null), 10)
        .unwrap();
    assert_ne!(a.id, b.id, "ids are unique");
    assert_eq!(
        a.owner,
        format!("import-{}", a.id),
        "the owner names the promise"
    );
    assert_eq!((a.state.name(), a.attempts), ("pending", 1));
    // Progress makes it running; it reads back as written.
    let running = v
        .progress_promise(&a.id, 1, Some(3), Some("a.cr3"), 11)
        .unwrap();
    assert_eq!(
        running.state,
        State::Running {
            done: 1,
            total: Some(3),
            note: Some("a.cr3".into())
        }
    );
    assert_eq!(v.promise(&a.id).unwrap(), Some(running));
    // Settled once, with its result; never changed again.
    let done = v
        .settle_promise(
            &a.id,
            State::Done {
                result: json!({ "imported": 3 }),
            },
            12,
        )
        .unwrap();
    assert_eq!(done.updated, 12);
    assert!(v.settle_promise(&a.id, State::Cancelled, 13).is_err());
    assert!(v.progress_promise(&a.id, 2, None, None, 13).is_err());
    assert!(v.ask_cancel_promise(&a.id, 13).is_err());
    assert!(
        v.settle_promise(&b.id, State::Pending, 13).is_err(),
        "not an outcome"
    );
    // A cancel asked is noted; a failure that may be retried goes back to
    // pending, one attempt more.
    assert!(v.ask_cancel_promise(&b.id, 13).unwrap().cancel_asked);
    v.settle_promise(
        &b.id,
        State::Failed {
            reason: "disk full".into(),
            retryable: true,
        },
        14,
    )
    .unwrap();
    let again = v.retry_promise(&b.id, 15).unwrap();
    assert_eq!(
        (again.state.name(), again.attempts, again.cancel_asked),
        ("pending", 2, false)
    );
    assert!(v.retry_promise(&a.id, 15).is_err(), "only a failed one");
    // Lists filter by state, owner and kind, newest first.
    let all: Vec<String> = v
        .promises(&Filter::default())
        .unwrap()
        .into_iter()
        .map(|p| p.id)
        .collect();
    assert_eq!(all, [b.id.clone(), a.id.clone()]);
    let done_only = Filter {
        states: vec!["done".into()],
        ..Filter::default()
    };
    assert_eq!(v.promises(&done_only).unwrap().len(), 1);
    let by_owner = Filter {
        owner: Some("export-1".into()),
        ..Filter::default()
    };
    assert_eq!(v.promises(&by_owner).unwrap()[0].id, b.id);
    let by_kind = Filter {
        kind: Some("nothing".into()),
        ..Filter::default()
    };
    assert!(v.promises(&by_kind).unwrap().is_empty());
    // Every change is announced: progress while unsettled, done once.
    let kinds: Vec<(&str, String)> = bus
        .since(0)
        .iter()
        .map(|e| (e.kind, e.payload["id"].as_str().unwrap_or("").to_string()))
        .collect();
    assert_eq!(
        kinds
            .iter()
            .filter(|(k, id)| *k == DONE && *id == a.id)
            .count(),
        1
    );
    assert!(kinds.iter().any(|(k, id)| *k == PROGRESS && *id == b.id));
    // Only a settled promise is forgotten.
    assert!(v.forget_promise(&b.id).is_err());
    assert!(v.forget_promise(&a.id).unwrap());
    assert_eq!(v.promise(&a.id).unwrap(), None);
    // A wait answers at once on a settled promise, at its timeout on one
    // that is not.
    let c = v.create_promise("t", "t-1", "t", json!(null), 20).unwrap();
    let start = std::time::Instant::now();
    let still = v
        .wait_promise(&c.id, std::time::Duration::from_millis(50), &|| false)
        .unwrap();
    assert_eq!(still.state.name(), "pending");
    assert!(start.elapsed() >= std::time::Duration::from_millis(50));
    v.settle_promise(&c.id, State::Cancelled, 21).unwrap();
    let settled = v
        .wait_promise(&c.id, std::time::Duration::from_secs(5), &|| false)
        .unwrap();
    assert_eq!(settled.state, State::Cancelled);
}

fn photo_file(image: u8, photo: u8, role: crate::FileRole, rank: u32) -> crate::PhotoFile {
    crate::PhotoFile {
        image: self::image(image).id,
        photo: self::image(photo).id,
        role,
        rank,
        added_at: 10 + u64::from(image),
        added_by: "import".into(),
    }
}

fn photo_files_are_one_photo_s_rows_read_by_photo_file_and_window<S: Store>(s: S) {
    use crate::FileRole::{Attachment, Camera, Master, Variant};
    use crate::PhotoFile;
    let mut s = with_images(s, 6);
    let (one, two) = (image(1).id, image(2).id);
    // Photo 1 has three files, photo 4 one; 6 has none.
    let rows = [
        photo_file(2, 1, Camera, 0),
        photo_file(3, 1, Variant, 1),
        photo_file(5, 4, Attachment, 0),
    ];
    for row in &rows {
        s.put_photo_file(row).unwrap();
    }
    s.put_photo_file(&photo_file(6, 1, Variant, 0)).unwrap();
    assert!(
        s.put_photo_file(&photo_file(9, 1, Camera, 0))
            .unwrap_err()
            .contains("no image"),
        "an unknown file"
    );
    assert!(
        s.put_photo_file(&photo_file(2, 9, Camera, 0))
            .unwrap_err()
            .contains("no image"),
        "an unknown photo"
    );
    assert!(
        s.put_photo_file(&photo_file(3, 1, Master, 0)).is_err(),
        "a master has no row"
    );
    // Read back by file and by photo, in the files' order.
    assert_eq!(s.photo_of(&two).unwrap(), Some(rows[0].clone()));
    assert_eq!(s.photo_of(&one).unwrap(), None, "a master has no row");
    let mut of_one = s.photo_files(&one).unwrap();
    PhotoFile::sort(&mut of_one);
    assert_eq!(
        of_one
            .iter()
            .map(|r| (r.image, r.role, r.rank))
            .collect::<Vec<_>>(),
        vec![
            (two, Camera, 0),
            (image(6).id, Variant, 0),
            (image(3).id, Variant, 1),
        ]
    );
    // A file belongs to one photo: put again, its row is replaced.
    s.put_photo_file(&photo_file(6, 4, Attachment, 1)).unwrap();
    assert_eq!(s.photo_files(&one).unwrap().len(), 2);
    assert_eq!(
        s.photo_of(&image(6).id).unwrap().unwrap().photo,
        image(4).id
    );
    // The windowed read: only the window's photos' rows.
    let mut window = s.photo_files_of(&[image(4).id, image(5).id]).unwrap();
    PhotoFile::sort(&mut window);
    assert_eq!(
        window.iter().map(|r| r.image).collect::<Vec<_>>(),
        vec![image(5).id, image(6).id]
    );
    assert_eq!(s.photo_files_of(&[]).unwrap(), Vec::new());
    assert_eq!(s.photo_files_of(&[image(9).id]).unwrap(), Vec::new());
    // Removed, a row is gone once.
    assert!(s.remove_photo_file(&image(6).id).unwrap());
    assert!(!s.remove_photo_file(&image(6).id).unwrap());
    // Rows are kept whole by a transaction rolled back.
    s.begin().unwrap();
    s.remove_photo_file(&two).unwrap();
    s.rollback().unwrap();
    assert_eq!(s.photo_of(&two).unwrap(), Some(rows[0].clone()));
}

fn removing_an_image_drops_its_photo_file_rows<S: Store>(s: S) {
    use crate::FileRole::Camera;
    let mut s = with_images(s, 4);
    s.put_photo_file(&photo_file(2, 1, Camera, 0)).unwrap();
    s.put_photo_file(&photo_file(4, 3, Camera, 0)).unwrap();
    // A master removed: its file becomes a plain image.
    assert!(s.remove_image(&image(1).id).unwrap());
    assert_eq!(s.photo_of(&image(2).id).unwrap(), None);
    assert!(s.image(&image(2).id).unwrap().is_some(), "the file stays");
    // A file removed: its photo has no file left.
    assert!(s.remove_image(&image(4).id).unwrap());
    assert_eq!(s.photo_files(&image(3).id).unwrap(), Vec::new());
}

fn files_attach_detach_hold_and_undo<S: Store>(mut s: S) {
    use crate::FileRole::{Camera, Master, Variant};
    // 1 and 3 are photos in the Library; 2 and 4 recorded off it (a
    // RAW's JPEG, a variant); 5 is unrelated, off it; 6 a photo off it.
    for i in 1..=6 {
        s.add_image(&image(i)).unwrap();
    }
    s.set_library_flag(&image(1).id, &crate::LibraryFlag::added())
        .unwrap();
    s.set_library_flag(&image(3).id, &crate::LibraryFlag::added())
        .unwrap();
    let v = Vault::new(s);
    let (raw, jpeg, other, variant, loose, off) = (
        image(1).id,
        image(2).id,
        image(3).id,
        image(4).id,
        image(5).id,
        image(6).id,
    );
    assert!(!v.holds(&jpeg).unwrap(), "not attached yet");
    let attached = v.attach_file(&raw, &jpeg, Camera, 0, "user", 20).unwrap();
    assert_eq!(attached.images.len(), 1);
    assert_eq!(attached.images[0].image, jpeg);
    assert!(attached.images[0].changed());
    // Held: the master and its file, not an unrelated file nor a file of
    // a photo off the Library.
    assert!(v.holds(&raw).unwrap(), "a master in the Library");
    assert!(v.holds(&jpeg).unwrap(), "a file of a photo in the Library");
    assert!(!v.holds(&loose).unwrap(), "an unrelated file");
    assert!(!v.holds(&image(9).id).unwrap(), "an unknown file");
    v.attach_file(&off, &loose, Camera, 0, "user", 20).unwrap();
    assert!(
        !v.holds(&loose).unwrap(),
        "a file of a photo off the Library"
    );
    // The audit records it on the file.
    let audit = v.audit(&jpeg).unwrap();
    let last = audit.last().unwrap();
    assert_eq!(last.field, crate::files::PHOTO_FILE);
    assert_eq!((last.old.clone(), last.who.as_str()), (None, "user"));
    assert_eq!(last.new.as_ref().unwrap()["role"], json!("camera"));
    // Attaching again the same way changes nothing.
    assert!(
        v.attach_file(&raw, &jpeg, Camera, 0, "user", 21)
            .unwrap()
            .is_empty()
    );
    // Refused: a file of another photo, a master attached, a file in the
    // Library, a photo that is a file, an unknown image, a master role.
    let refused = |r: Result<crate::Changes, String>, what: &str| {
        assert!(r.is_err(), "{what} is refused");
    };
    refused(
        v.attach_file(&other, &jpeg, Camera, 0, "user", 22),
        "a file already of a photo",
    );
    refused(
        v.attach_file(&other, &raw, Camera, 0, "user", 22),
        "a photo in the Library",
    );
    refused(
        v.attach_file(&jpeg, &variant, Variant, 0, "user", 22),
        "a file made a photo",
    );
    refused(
        v.attach_file(&raw, &image(9).id, Camera, 0, "user", 22),
        "an unknown file",
    );
    refused(
        v.attach_file(&raw, &variant, Master, 0, "user", 22),
        "a master role",
    );
    refused(v.attach_file(&raw, &raw, Camera, 0, "user", 22), "itself");
    refused(v.detach_file(&variant, "user", 22), "a file of no photo");
    // A photo with files is never attached to another.
    refused(
        v.attach_file(&raw, &off, Variant, 0, "user", 22),
        "a photo with files of its own",
    );
    let variant_attached = v
        .attach_file(&raw, &variant, Variant, 0, "user", 23)
        .unwrap();
    // The photo's files: its master first, then by role.
    assert_eq!(
        v.files(&raw)
            .unwrap()
            .iter()
            .map(|f| (f.image, f.role))
            .collect::<Vec<_>>(),
        vec![(raw, Master), (jpeg, Camera), (variant, Variant)]
    );
    assert_eq!(v.files(&other).unwrap().len(), 1, "a one-file photo");
    assert!(v.files(&image(9).id).is_err());
    assert_eq!(
        v.files_of(&[raw, other])
            .unwrap()
            .iter()
            .map(|f| f.image)
            .collect::<Vec<_>>(),
        vec![jpeg, variant]
    );
    assert_eq!(v.photo_of(&jpeg).unwrap().unwrap().photo, raw);
    // Undo of the attach: the JPEG is a plain image again, not held; redo
    // ties it back.
    v.revert(&variant_attached).unwrap();
    let done = v.revert(&attached).unwrap();
    assert_eq!(done.changed, 1, "{done:?}");
    assert_eq!(v.photo_of(&jpeg).unwrap(), None);
    assert!(!v.holds(&jpeg).unwrap());
    assert_eq!(v.files(&raw).unwrap().len(), 1);
    v.replay(&attached).unwrap();
    assert_eq!(v.photo_of(&jpeg).unwrap().unwrap().role, Camera);
    assert!(v.holds(&jpeg).unwrap());
    // A detach, undone and redone.
    let detached = v.detach_file(&jpeg, "user", 30).unwrap();
    assert!(!v.holds(&jpeg).unwrap());
    assert_eq!(
        v.audit(&jpeg).unwrap().last().unwrap().new,
        None,
        "the detach audited"
    );
    v.revert(&detached).unwrap();
    assert_eq!(v.photo_of(&jpeg).unwrap().unwrap().photo, raw);
    v.replay(&detached).unwrap();
    assert_eq!(v.photo_of(&jpeg).unwrap(), None);
    // An undo never takes a row it no longer finds: attached elsewhere
    // since, the file keeps its new photo.
    v.revert(&detached).unwrap();
    v.detach_file(&jpeg, "user", 31).unwrap();
    v.attach_file(&other, &jpeg, Camera, 0, "user", 32).unwrap();
    let kept = v.revert(&attached).unwrap();
    assert_eq!(kept.kept, 1, "{kept:?}");
    assert_eq!(v.photo_of(&jpeg).unwrap().unwrap().photo, other);
}

/// Pair (`docs/design/raw-jpeg-pairs.md`): the RAW stays the photo, its
/// marks merged with the JPEG's, the JPEG its `camera` file off the
/// Library, its album place and stack place taken by the RAW; one step
/// undone and redone. Unpair makes the JPEG a photo again, with the
/// photo's marks and its own versions.
fn two_photos_are_paired_unpaired_and_undone<S: Store>(mut s: S) {
    use crate::versions::Version;
    for i in 1..=4 {
        s.add_to_library(&image(i)).unwrap();
    }
    let (raw, jpeg, other, fourth) = (image(1).id, image(2).id, image(3).id, image(4).id);
    // Marks set by an import, never audited: an undo sets them back too.
    s.set_field(&raw, RATING, Some(&json!(3))).unwrap();
    s.set_field(&raw, LABELS, Some(&json!(["red"]))).unwrap();
    s.set_field(&jpeg, RATING, Some(&json!(5))).unwrap();
    s.set_field(&jpeg, TAGS, Some(&json!(["sea"]))).unwrap();
    s.set_field(&jpeg, PICKED, Some(&json!(true))).unwrap();
    let v = Vault::new(s);
    let edit = Version::new(jpeg, Vec::new(), json!({ "exposure": 1 }), "user", 2);
    v.add_version(&edit).unwrap();
    let (_, _) = v
        .create_album(Some("trip"), "Trip", &[other, jpeg])
        .unwrap();
    let burst = v
        .create_stack(&[jpeg, other, fourth], Some(jpeg), "user", 3)
        .unwrap();

    let (paired, step) = v.pair(&[(raw, jpeg)], "user", 10).unwrap();
    assert_eq!(paired.len(), 1);
    assert_eq!(paired[0].photo, raw.hex());
    assert_eq!(paired[0].hidden_versions, 1);
    assert_eq!(paired[0].conflicts.len(), 1, "two ratings: {paired:?}");
    assert_eq!(paired[0].conflicts[0].mark, RATING);
    // One photo: the RAW's marks with the JPEG's merged in.
    let field =
        |id: &ImageId, name: &str| v.fields_of(&[*id], &[name]).unwrap()[0].get(name).cloned();
    assert_eq!(field(&raw, RATING), Some(json!(3)));
    assert_eq!(field(&raw, TAGS), Some(json!(["sea"])));
    assert_eq!(field(&raw, PICKED), Some(json!(true)));
    assert_eq!(field(&raw, LABELS), Some(json!(["red"])));
    assert!(!v.in_library(&jpeg).unwrap(), "the JPEG off the Library");
    assert!(v.holds(&jpeg).unwrap(), "held as the photo's file");
    assert_eq!(
        v.photo_of(&jpeg).unwrap().unwrap().role,
        crate::FileRole::Camera
    );
    assert_eq!(
        v.album("trip").unwrap().unwrap().images,
        vec![other.hex(), raw.hex()]
    );
    let stack = v.stack(&burst.id).unwrap().unwrap();
    assert_eq!(stack.top, raw.hex(), "the RAW took the JPEG's place on top");
    assert!(stack.contains(&raw) && !stack.contains(&jpeg));
    // Audited on both.
    let last = |id: &ImageId| v.audit(id).unwrap().last().unwrap().field.clone();
    assert_eq!(last(&jpeg), crate::files::PHOTO_FILE);
    assert_eq!(last(&raw), crate::files::PHOTO_FILE);

    // Undone: two photos again, each with its own marks, album and stack.
    v.revert(&step).unwrap();
    assert!(v.in_library(&jpeg).unwrap());
    assert_eq!(v.photo_of(&jpeg).unwrap(), None);
    assert_eq!(field(&raw, TAGS), None);
    assert_eq!(field(&raw, PICKED), None);
    assert_eq!(field(&raw, RATING), Some(json!(3)));
    assert_eq!(
        v.album("trip").unwrap().unwrap().images,
        vec![other.hex(), jpeg.hex()]
    );
    assert_eq!(v.stack(&burst.id).unwrap().unwrap().top, jpeg.hex());
    // Redone: one photo again.
    v.replay(&step).unwrap();
    assert!(!v.in_library(&jpeg).unwrap());
    assert_eq!(v.photo_of(&jpeg).unwrap().unwrap().photo, raw);
    assert_eq!(field(&raw, TAGS), Some(json!(["sea"])));

    // Unpair (by the photo): the JPEG is a photo again, with a copy of
    // the photo's marks, beside it in its album, its version back.
    v.apply(
        &[Command::set(raw, TITLE_FIELD, json!("Harbour"))],
        "user",
        None,
        11,
    )
    .unwrap();
    let (unpaired, undo) = v.unpair(&[raw], "user", 12).unwrap();
    assert_eq!(unpaired.len(), 1);
    assert_eq!(
        (unpaired[0].file.clone(), unpaired[0].versions),
        (jpeg.hex(), 1)
    );
    assert!(v.in_library(&jpeg).unwrap());
    assert_eq!(v.photo_of(&jpeg).unwrap(), None);
    assert_eq!(field(&jpeg, TITLE_FIELD), Some(json!("Harbour")));
    assert_eq!(field(&jpeg, LABELS), Some(json!(["red"])));
    assert_eq!(v.heads(&jpeg).unwrap().len(), 1, "its own version");
    assert_eq!(
        v.album("trip").unwrap().unwrap().images,
        vec![other.hex(), raw.hex(), jpeg.hex()]
    );
    assert!(
        v.unpair(&[raw], "user", 13).is_err(),
        "nothing left to unpair"
    );
    // Unpair undone: the pair again; redone: two photos.
    v.revert(&undo).unwrap();
    assert_eq!(v.photo_of(&jpeg).unwrap().unwrap().photo, raw);
    assert!(!v.in_library(&jpeg).unwrap());
    assert_eq!(field(&jpeg, TITLE_FIELD), None);
    v.replay(&undo).unwrap();
    assert!(v.in_library(&jpeg).unwrap());
    // Unpair by the file works the same.
    v.revert(&undo).unwrap();
    let (by_file, _) = v.unpair(&[jpeg], "user", 14).unwrap();
    assert_eq!(by_file[0].photo, raw.hex());
}

const TITLE_FIELD: &str = crate::fields::TITLE;

/// Pairing refuses the same image twice, images off the Library, a file
/// already paired and a RAW that has its camera file; nothing is written.
fn pairing_refuses_what_is_no_pair<S: Store>(mut s: S) {
    for i in 1..=5 {
        s.add_to_library(&image(i)).unwrap();
    }
    s.set_library_flag(&image(5).id, &crate::LibraryFlag::default())
        .unwrap();
    let v = Vault::new(s);
    let (a, b, c, d, off) = (
        image(1).id,
        image(2).id,
        image(3).id,
        image(4).id,
        image(5).id,
    );
    let refused = |pairs: &[(ImageId, ImageId)], what: &str| {
        assert!(v.pair(pairs, "user", 1).is_err(), "{what} is refused");
    };
    refused(&[], "nothing");
    refused(&[(a, a)], "a photo with itself");
    refused(&[(a, b), (c, b)], "an image in two pairs");
    refused(&[(a, off)], "a photo off the Library");
    refused(&[(a, image(9).id)], "an unknown image");
    v.pair(&[(a, b)], "user", 2).unwrap();
    refused(&[(c, b)], "a file already paired");
    refused(&[(b, c)], "a file made a photo");
    refused(&[(a, c)], "a RAW with a camera file");
    // All or nothing: a good pair beside a refused one is not made.
    refused(&[(c, d), (a, off)], "a batch with one refused");
    assert_eq!(v.photo_of(&d).unwrap(), None);
    assert!(v.in_library(&d).unwrap());
    assert!(v.unpair(&[c], "user", 3).is_err(), "no file to unpair");
}

fn names(path: &str) -> Vec<String> {
    crate::vfolders::path_names(path)
}

fn vfolder_ids<S: Store>(v: &Vault<S>, path: &str, recursive: bool) -> Vec<ImageId> {
    let id = v.vfolder_tree().unwrap().at(path).unwrap();
    v.vfolder_photos(id, recursive, 0, 100).unwrap().0
}

/// Virtual folders: a photo is linked to several folders as aliases; a
/// folder counts its own photos and, recursively, those below it, each
/// once; unlinking keeps the photo in the Library and its other folders.
fn vfolders_link_photos_many_to_many_and_count_them_once<S: Store>(s: S) {
    use crate::vfolders::ROOT;
    let v = Vault::new(with_images(s, 3));
    let id = |n: u8| image(n).id;
    let (japan, _) = v.create_vfolder(ROOT, "Japan").unwrap();
    let (kyoto, _) = v.create_vfolder(japan.id, "Kyoto").unwrap();
    let (best, _) = v.create_vfolder(ROOT, "Best").unwrap();
    assert!(
        v.create_vfolder(ROOT, "japan")
            .unwrap_err()
            .contains("already"),
        "a sibling's name, whatever the case"
    );
    v.add_to_vfolder(japan.id, &[id(1)]).unwrap();
    v.add_to_vfolder(kyoto.id, &[id(1), id(2)]).unwrap();
    v.add_to_vfolder(best.id, &[id(2)]).unwrap();
    let again = v.add_to_vfolder(best.id, &[id(2)]).unwrap();
    assert!(again.is_empty(), "linked twice changes nothing");
    assert_eq!(v.vfolders_of(&id(2)).unwrap(), vec![kyoto.id, best.id]);
    let top = v.vfolder_list(ROOT).unwrap();
    let counts: Vec<(&str, usize, usize)> = top
        .iter()
        .map(|e| (e.folder.name.as_str(), e.direct, e.recursive))
        .collect();
    assert_eq!(counts, vec![("Japan", 1, 2), ("Best", 1, 1)]);
    assert_eq!(v.vfolder_entry(ROOT).unwrap().recursive, 2);
    assert_eq!(top[0].children, 1);
    assert_eq!(v.vfolder_list(japan.id).unwrap()[0].path, "Japan/Kyoto");
    assert_eq!(vfolder_ids(&v, "Japan", true), vec![id(1), id(2)]);
    assert_eq!(vfolder_ids(&v, "japan", false), vec![id(1)]);
    let (page, total) = v.vfolder_photos(japan.id, true, 1, 1).unwrap();
    assert_eq!((page, total), (vec![id(2)], 2));
    assert!(
        v.add_to_vfolder(99, &[id(1)])
            .unwrap_err()
            .contains("no virtual folder")
    );
    v.remove_from_vfolder(kyoto.id, &[id(2)]).unwrap();
    assert_eq!(v.vfolders_of(&id(2)).unwrap(), vec![best.id]);
    assert_eq!(
        v.images().unwrap().len(),
        3,
        "unlinked, still in the Library"
    );
}

/// A folder moves with what it holds, never into itself or below it; the
/// root is never moved, renamed or deleted; a folder holding photos is
/// deleted only when they are unlinked, one holding folders never.
fn a_vfolder_moves_renames_and_deletes_only_as_the_rules_say<S: Store>(s: S) {
    use crate::vfolders::ROOT;
    let v = Vault::new(with_images(s, 2));
    let id = |n: u8| image(n).id;
    let (a, _) = v.create_vfolder(ROOT, "A").unwrap();
    let (b, _) = v.create_vfolder(a.id, "B").unwrap();
    let (c, _) = v.create_vfolder(b.id, "C").unwrap();
    assert!(v.move_vfolder(a.id, c.id).unwrap_err().contains("below it"));
    assert!(v.move_vfolder(a.id, a.id).unwrap_err().contains("itself"));
    assert!(v.move_vfolder(ROOT, a.id).is_err());
    assert!(v.rename_vfolder(ROOT, "X").is_err());
    assert!(v.delete_vfolder(ROOT, true).is_err());
    assert!(v.move_vfolder(c.id, b.id).unwrap().is_empty(), "same place");
    v.move_vfolder(c.id, ROOT).unwrap();
    assert_eq!(v.vfolder_tree().unwrap().path(c.id), "C");
    v.rename_vfolder(c.id, "Kyoto").unwrap();
    assert_eq!(v.vfolder_tree().unwrap().at("kyoto"), Some(c.id));
    assert!(v.rename_vfolder(c.id, "a").unwrap_err().contains("already"));
    assert!(v.rename_vfolder(c.id, "x/y").is_err());
    v.add_to_vfolder(b.id, &[id(1), id(2)]).unwrap();
    assert!(
        v.delete_vfolder(a.id, true)
            .unwrap_err()
            .contains("holds folders")
    );
    assert!(
        v.delete_vfolder(b.id, false)
            .unwrap_err()
            .contains("unlink")
    );
    let gone = v.delete_vfolder(b.id, true).unwrap();
    assert_eq!(gone.documents.len(), 3, "two unlinks and the folder");
    assert_eq!(v.vfolder_tree().unwrap().at("A/B"), None);
    assert_eq!(v.images().unwrap().len(), 2, "its photos stay");
}

/// Every virtual folder change is one step the Library's undo takes back
/// and puts again; a link changed since is kept.
fn vfolder_changes_are_undone_and_redone<S: Store>(s: S) {
    use crate::vfolders::ROOT;
    let v = Vault::new(with_images(s, 2));
    let id = |n: u8| image(n).id;
    let (a, made) = v.create_vfolder(ROOT, "A").unwrap();
    let (b, _) = v.create_vfolder(ROOT, "B").unwrap();
    let added = v.add_to_vfolder(a.id, &[id(1), id(2)]).unwrap();
    let moved = v.move_vfolder(a.id, b.id).unwrap();
    // As the Library's history keeps them: in JSON.
    let moved: crate::Changes =
        serde_json::from_value(serde_json::to_value(&moved).unwrap()).unwrap();
    v.revert(&moved).unwrap();
    assert_eq!(v.vfolder_tree().unwrap().path(a.id), "A");
    v.replay(&moved).unwrap();
    assert_eq!(v.vfolder_tree().unwrap().path(a.id), "B/A");
    let renamed = v.rename_vfolder(a.id, "Z").unwrap();
    v.revert(&renamed).unwrap();
    assert_eq!(v.vfolder_tree().unwrap().at("B/A"), Some(a.id));
    v.revert(&added).unwrap();
    assert!(vfolder_ids(&v, "B/A", false).is_empty());
    v.replay(&added).unwrap();
    assert_eq!(vfolder_ids(&v, "B/A", false), vec![id(1), id(2)]);
    let gone = v.delete_vfolder(a.id, true).unwrap();
    assert_eq!(v.vfolder_tree().unwrap().at("B/A"), None);
    let back = v.revert(&gone).unwrap();
    // Folder rows and links are not images: counted apart.
    assert_eq!(
        (back.changed, back.kept, back.folders, back.folders_kept),
        (0, 0, 3, 0),
        "two links and the folder: {back:?}"
    );
    assert_eq!(vfolder_ids(&v, "B/A", false), vec![id(1), id(2)]);
    v.replay(&gone).unwrap();
    v.revert(&gone).unwrap();
    // A link taken out since stays out when the add is undone: kept.
    v.remove_from_vfolder(a.id, &[id(2)]).unwrap();
    let kept = v.revert(&added).unwrap();
    assert_eq!(
        (kept.changed, kept.kept, kept.folders, kept.folders_kept),
        (0, 0, 1, 1),
        "{kept:?}"
    );
    v.revert(&moved).unwrap();
    let undone = v.revert(&made).unwrap();
    assert_eq!(
        (undone.changed, undone.folders, undone.folders_kept),
        (0, 1, 0),
        "{undone:?}"
    );
    assert_eq!(v.vfolder_tree().unwrap().at("A"), None);
}

/// Placing photos at a path makes the folders missing on the way, once;
/// the empty path is the root.
fn placing_in_a_vfolder_makes_its_path_once<S: Store>(s: S) {
    let v = Vault::new(with_images(s, 3));
    let id = |n: u8| image(n).id;
    let first = v
        .place_in_vfolder(&names("Japan/2019/Kyoto"), &[id(1)])
        .unwrap();
    assert_eq!(first.documents.len(), 4, "three folders and a link");
    let second = v
        .place_in_vfolder(&names("japan/2019/Nara"), &[id(2)])
        .unwrap();
    assert_eq!(second.documents.len(), 2, "one folder and a link");
    v.place_in_vfolder(&[], &[id(3)]).unwrap();
    let tree = v.vfolder_tree().unwrap();
    assert_eq!(tree.folders.len(), 5, "the root and four");
    assert_eq!(vfolder_ids(&v, "Japan", true), vec![id(1), id(2)]);
    assert_eq!(vfolder_ids(&v, "", false), vec![id(3)]);
    assert_eq!(v.vfolder_entry(crate::vfolders::ROOT).unwrap().recursive, 3);
    v.revert(&first).unwrap();
    assert_eq!(v.vfolder_tree().unwrap().at("Japan/2019/Kyoto"), None);
    assert!(v.vfolder_tree().unwrap().at("Japan/2019/Nara").is_some());
}

/// The tree of a library made before virtual folders is built once:
/// photos already linked are left, a second run does nothing.
fn seeding_vfolders_runs_once<S: Store>(s: S) {
    let v = Vault::new(with_images(s, 3));
    let id = |n: u8| image(n).id;
    v.place_in_vfolder(&names("Mine"), &[id(3)]).unwrap();
    let place = |i: &ImageId| {
        Ok(Some(if *i == id(1) {
            names("Japan/Kyoto")
        } else {
            names("Japan")
        }))
    };
    assert_eq!(v.seed_vfolders(place).unwrap(), 2);
    assert_eq!(vfolder_ids(&v, "Japan", true), vec![id(1), id(2)]);
    assert_eq!(vfolder_ids(&v, "Mine", true), vec![id(3)], "left as it was");
    let folders = v.vfolder_tree().unwrap().folders.len();
    assert_eq!(v.seed_vfolders(place).unwrap(), 0, "once");
    assert_eq!(v.vfolder_tree().unwrap().folders.len(), folders);
    assert_eq!(v.vfolders_of(&id(1)).unwrap().len(), 1);
}

/// The search key `vfolder:` (alias `in:`) holds a virtual folder's
/// photos and those below it; `vfolder:=` its own only; `-` the others.
/// It reads back as it was written.
fn the_vfolder_key_selects_by_virtual_path<S: Store>(s: S) {
    let v = Vault::new(with_images(s, 3));
    let id = |n: u8| image(n).id;
    v.place_in_vfolder(&names("Japan"), &[id(1)]).unwrap();
    v.place_in_vfolder(&names("Japan/Kyoto"), &[id(2)]).unwrap();
    v.place_in_vfolder(&names("Best"), &[id(2), id(3)]).unwrap();
    let text = |t: &str| {
        let rules = crate::rules::parse_text(t).unwrap();
        assert_eq!(
            crate::rules::parse_text(&crate::rules::to_text(&rules)).unwrap(),
            rules,
            "{t} reads back"
        );
        let cursor = v
            .open_cursor(Query {
                rules: Some(rules),
                ..Query::default()
            })
            .unwrap();
        let got = v.cursor_ids(cursor.id, 0, 99).unwrap();
        v.close_cursor(cursor.id);
        let mut got = got;
        got.sort();
        got
    };
    assert_eq!(text("vfolder:Japan"), vec![id(1), id(2)]);
    assert_eq!(text("in:japan"), vec![id(1), id(2)], "the alias, any case");
    assert_eq!(text("vfolder:=Japan"), vec![id(1)]);
    assert_eq!(text("vfolder:Japan/Kyoto"), vec![id(2)]);
    assert_eq!(text("-vfolder:Japan"), vec![id(3)]);
    assert_eq!(
        text("vfolder:Japan vfolder:Best"),
        vec![id(1), id(2), id(3)]
    );
    assert_eq!(text("+vfolder:Japan +vfolder:Best"), vec![id(2)]);
    assert_eq!(text("vfolder:Nowhere"), Vec::<ImageId>::new());
    assert_eq!(text("vfolder:\"Japan/Kyoto\""), vec![id(2)]);
}
