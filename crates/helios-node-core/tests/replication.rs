//! The person's marks replicated between three nodes of one library
//! (`helios_node_core::shared`): ratings, picks, rejects, colour labels,
//! keywords and albums, last writer per field. The three vaults live in
//! this process and exchange through `shared::sync_with`, which answers
//! as the object socket's `library.exchange` does, so no link is opened.
//!
//! - marks made on one node reach the two others, even through a relay,
//!   and survive that node's loss;
//! - concurrent writes to one field converge on the last writer
//!   everywhere, and the conflict is kept on the nodes that saw it;
//! - concurrent writes to different fields both survive;
//! - a write made after seeing another is no conflict;
//! - a virtual folder made on one node, filled on another and renamed on
//!   a third converges, and a removal (a link, a folder) propagates;
//! - keywords and album members are add-wins sets: concurrent adds on two
//!   nodes both survive, a remove takes only what it saw;
//! - a version of a photo's edit made on one node, a stack built on
//!   another and its top changed on a third converge on all three;
//!   concurrent adds to a stack both survive;
//! - a conflict shows as a decision on the node that saw both sides; keeping
//!   its other side writes it again and replicates, and a batch accept
//!   clears every conflict of its group;
//! - losing a node loses none of it;
//! - a folder id the vault hands out again after a delete is a new
//!   folder, never the deleted one under its old key;
//! - a write is stamped when it is made (a hybrid logical clock), not
//!   when its node publishes it;
//! - a tombstone is kept while a member may not have seen it, collected
//!   once every member has, and a member taken out of the library writes
//!   no more.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use helios_node_core::conflicts::{self, Keep};
use helios_node_core::{nodes, shared};
use helios_vault::fields::Command;
use helios_vault::shared::DOCS;
use helios_vault::versions::Version;
use helios_vault::vfolders::{FolderId, ROOT};
use helios_vault::{ImageId, MemoryStore, Vault};
use serde_json::{Value, json};

struct Node {
    dir: PathBuf,
    vault: Vault<MemoryStore>,
}

impl Node {
    /// A node, joined to `library` when given (else it mints its own).
    fn new(library: Option<&str>) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "hl-repl-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let vault = Vault::new(MemoryStore::default());
        nodes::run(&vault, nodes::PAIRING, &json!({})).unwrap();
        if let Some(library) = library {
            shared::join(&vault, library).unwrap();
        }
        Node { dir, vault }
    }

    fn vault_id(&self) -> String {
        nodes::run(&self.vault, nodes::PAIRING, &json!({})).unwrap()["vault_id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn library(&self) -> String {
        shared::library_id(&self.vault).unwrap()
    }

    /// Imports files of these bytes: their ids.
    fn imports(&self, files: &[(&str, &[u8])]) -> Vec<ImageId> {
        let folder = self.dir.join("photos");
        std::fs::create_dir_all(&folder).unwrap();
        for (name, bytes) in files {
            std::fs::write(folder.join(name), bytes).unwrap();
        }
        self.vault.import(&folder, 10).unwrap();
        files
            .iter()
            .map(|(name, _)| self.vault.at_path(&folder.join(name)).unwrap().unwrap().0)
            .collect()
    }

    fn mark(&self, commands: &[Command]) {
        self.vault.apply(commands, "user", None, 1).unwrap();
        // Stamped when published: a millisecond apart from the next.
        shared::publish(&self.vault).unwrap();
        std::thread::sleep(Duration::from_millis(3));
    }

    fn field(&self, id: ImageId, name: &str) -> Value {
        self.vault.fields_of(&[id], &[name]).unwrap()[0]
            .get(name)
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// The virtual folder at `path`, if it is here.
    fn folder(&self, path: &str) -> Option<FolderId> {
        self.vault.vfolder_tree().unwrap().at(path)
    }

    /// The photos of the folder at `path`, sorted.
    fn folder_photos(&self, path: &str) -> Vec<ImageId> {
        let id = self
            .folder(path)
            .unwrap_or_else(|| panic!("no folder {path}"));
        let mut photos = self.vault.vfolder_photos(id, false, 0, 1000).unwrap().0;
        photos.sort();
        photos
    }

    /// The names of the folders in the root.
    fn top_folders(&self) -> Vec<String> {
        self.vault
            .vfolder_list(ROOT)
            .unwrap()
            .into_iter()
            .map(|e| e.folder.name)
            .collect()
    }

    fn album(&self, name: &str) -> Vec<String> {
        let mut images = self
            .vault
            .albums()
            .unwrap()
            .into_iter()
            .find(|a| a.name == name)
            .unwrap_or_else(|| panic!("no album {name}"))
            .images;
        images.sort();
        images
    }

    /// A set field's elements, sorted.
    fn set(&self, id: ImageId, name: &str) -> Vec<String> {
        let mut items: Vec<String> = self.field(id, name).as_array().map_or_else(Vec::new, |l| {
            l.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        });
        items.sort();
        items
    }

    fn sync(&self, other: &Node) {
        shared::sync_with(&self.vault, &other.vault).unwrap();
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn three() -> (Node, Node, Node) {
    let a = Node::new(None);
    let library = a.library();
    let b = Node::new(Some(&library));
    let c = Node::new(Some(&library));
    (a, b, c)
}

/// Every pair exchanges, twice: what each knows reaches all.
fn mesh(nodes: &[&Node]) {
    for _ in 0..2 {
        for (i, x) in nodes.iter().enumerate() {
            for y in &nodes[i + 1..] {
                x.sync(y);
            }
        }
    }
}

#[test]
fn marks_made_on_one_node_reach_the_others_and_survive_its_loss() {
    let (a, b, c) = three();
    let ids = a.imports(&[("one.jpg", b"first photo"), ("two.jpg", b"second photo")]);
    a.mark(&[
        Command::set(ids[0], "rating", json!(4)),
        Command::set(ids[0], "picked", json!(true)),
        Command::add(ids[0], "labels", "red"),
        Command::add(ids[0], "tags", "Trip|Rome"),
        Command::set(ids[1], "rejected", json!(true)),
    ]);
    a.vault.create_album(None, "Rome", &ids).unwrap();
    // B learns from A; C only from B (A is never reached by C).
    b.sync(&a);
    c.sync(&b);
    drop(a);
    for node in [&b, &c] {
        assert_eq!(node.field(ids[0], "rating"), json!(4));
        assert_eq!(node.field(ids[0], "picked"), json!(true));
        assert_eq!(node.field(ids[0], "labels"), json!(["red"]));
        assert_eq!(node.field(ids[0], "tags"), json!(["Trip|Rome"]));
        assert_eq!(node.field(ids[1], "rejected"), json!(true));
        let albums = node.vault.albums().unwrap();
        let rome = albums.iter().find(|a| a.name == "Rome").expect("the album");
        assert_eq!(
            rome.images,
            ids.iter().map(ImageId::hex).collect::<Vec<_>>()
        );
        // The writes are audited as the exchange's, naming the writer.
        let audit = node.vault.audit(&ids[0]).unwrap();
        assert!(
            audit.iter().all(|e| e.who.starts_with("sync:")),
            "{audit:?}"
        );
    }
    // B and C go on without A, and their own exchange finds nothing new.
    let again = shared::sync_with(&b.vault, &c.vault).unwrap();
    assert_eq!(again.received, 0, "{again:?}");
}

#[test]
fn concurrent_ratings_converge_on_the_last_writer_and_the_conflict_is_kept() {
    let (a, b, c) = three();
    let id = a.imports(&[("one.jpg", b"a photo")])[0];
    a.mark(&[Command::set(id, "rating", json!(3))]);
    mesh(&[&a, &b, &c]);
    // Apart, B then C rate it, neither seeing the other.
    b.mark(&[Command::set(id, "rating", json!(2))]);
    c.mark(&[Command::set(id, "rating", json!(5))]);
    mesh(&[&a, &b, &c]);
    for node in [&a, &b, &c] {
        assert_eq!(node.field(id, "rating"), json!(5), "the last writer wins");
    }
    let kept = shared::conflicts(&b.vault).unwrap();
    assert_eq!(kept.len(), 1, "{kept:#?}");
    assert_eq!(kept[0]["winner"]["value"], json!(5));
    assert_eq!(kept[0]["loser"]["value"], json!(2));
    assert_eq!(kept[0]["kind"], shared::FIELD);
    // The same rule on every node: settled, nothing moves any more.
    mesh(&[&a, &b, &c]);
    for node in [&a, &b, &c] {
        assert_eq!(node.field(id, "rating"), json!(5));
    }
}

#[test]
fn concurrent_writes_to_different_fields_both_survive() {
    let (a, b, c) = three();
    let id = a.imports(&[("one.jpg", b"a photo")])[0];
    mesh(&[&a, &b, &c]);
    b.mark(&[Command::set(id, "rating", json!(1))]);
    c.mark(&[Command::add(id, "tags", "Sea")]);
    mesh(&[&a, &b, &c]);
    for node in [&a, &b, &c] {
        assert_eq!(node.field(id, "rating"), json!(1));
        assert_eq!(node.field(id, "tags"), json!(["Sea"]));
    }
    assert!(shared::conflicts(&a.vault).unwrap().is_empty());
}

#[test]
fn a_write_made_after_seeing_another_is_no_conflict() {
    let (a, b, _c) = three();
    let id = a.imports(&[("one.jpg", b"a photo")])[0];
    a.mark(&[Command::set(id, "rating", json!(3))]);
    b.sync(&a);
    b.mark(&[Command::set(id, "rating", json!(1))]);
    b.sync(&a);
    assert_eq!(a.field(id, "rating"), json!(1));
    assert!(shared::conflicts(&a.vault).unwrap().is_empty());
    assert!(shared::conflicts(&b.vault).unwrap().is_empty());
}

fn sorted(mut ids: Vec<ImageId>) -> Vec<ImageId> {
    ids.sort();
    ids
}

#[test]
fn a_virtual_folder_made_on_one_node_filled_on_another_and_renamed_on_a_third_converges() {
    let (a, b, c) = three();
    let ids = a.imports(&[("one.jpg", b"first photo"), ("two.jpg", b"second photo")]);
    let (trip, _) = a.vault.create_vfolder(ROOT, "Trip").unwrap();
    a.vault.create_vfolder(trip.id, "Day 1").unwrap();
    mesh(&[&a, &b, &c]);
    let on_b = b.folder("Trip").expect("the folder reached B");
    b.vault.add_to_vfolder(on_b, &ids).unwrap();
    let day = b.folder("Trip/Day 1").expect("and its child");
    b.vault.add_to_vfolder(day, &ids[..1]).unwrap();
    mesh(&[&a, &b, &c]);
    let on_c = c.folder("Trip").unwrap();
    c.vault.rename_vfolder(on_c, "Rome").unwrap();
    mesh(&[&a, &b, &c]);
    for node in [&a, &b, &c] {
        assert_eq!(node.folder("Trip"), None);
        assert_eq!(node.folder_photos("Rome"), sorted(ids.clone()));
        assert_eq!(node.folder_photos("Rome/Day 1"), vec![ids[0]]);
        assert_eq!(
            node.top_folders().iter().filter(|n| *n == "Rome").count(),
            1,
            "one folder, not one per node: {:?}",
            node.top_folders()
        );
    }
    // Settled: another round moves nothing.
    let again = shared::sync_with(&b.vault, &c.vault).unwrap();
    assert_eq!(again.received, 0, "{again:?}");
    assert!(shared::conflicts(&a.vault).unwrap().is_empty());
}

#[test]
fn a_removal_propagates() {
    let (a, b, c) = three();
    let ids = a.imports(&[("one.jpg", b"first photo"), ("two.jpg", b"second photo")]);
    let (trip, _) = a.vault.create_vfolder(ROOT, "Trip").unwrap();
    a.vault.add_to_vfolder(trip.id, &ids).unwrap();
    let (old, _) = a.vault.create_vfolder(ROOT, "Old").unwrap();
    a.vault.add_to_vfolder(old.id, &ids[..1]).unwrap();
    mesh(&[&a, &b, &c]);
    // B takes a photo out of Trip; C deletes Old, unlinking its photo.
    b.vault
        .remove_from_vfolder(b.folder("Trip").unwrap(), &ids[..1])
        .unwrap();
    c.vault
        .delete_vfolder(c.folder("Old").unwrap(), true)
        .unwrap();
    mesh(&[&a, &b, &c]);
    for node in [&a, &b, &c] {
        assert_eq!(node.folder_photos("Trip"), vec![ids[1]]);
        assert_eq!(node.folder("Old"), None, "{:?}", node.top_folders());
    }
    // Gone for good: nothing brings them back.
    mesh(&[&a, &b, &c]);
    for node in [&a, &b, &c] {
        assert_eq!(node.folder_photos("Trip"), vec![ids[1]]);
        assert_eq!(node.folder("Old"), None);
    }
}

#[test]
fn concurrent_keyword_and_album_adds_on_two_nodes_both_survive() {
    let (a, b, c) = three();
    let ids = a.imports(&[
        ("one.jpg", b"first photo"),
        ("two.jpg", b"second photo"),
        ("three.jpg", b"third photo"),
    ]);
    a.mark(&[Command::add(ids[0], "tags", "Sea")]);
    let album = a.vault.create_album(None, "Best", &ids[..1]).unwrap();
    mesh(&[&a, &b, &c]);
    // Apart: B adds Rome, C adds Paris and removes Sea; each adds a photo
    // to the album.
    b.mark(&[Command::add(ids[0], "tags", "Rome")]);
    c.mark(&[
        Command::add(ids[0], "tags", "Paris"),
        Command::remove(ids[0], "tags", "Sea"),
    ]);
    let id = |node: &Node| {
        node.vault
            .albums()
            .unwrap()
            .into_iter()
            .find(|x| x.name == "Best")
            .unwrap()
            .id
    };
    let _ = album;
    b.vault.add_to_album(&id(&b), &ids[1..2]).unwrap();
    std::thread::sleep(Duration::from_millis(3));
    c.vault.add_to_album(&id(&c), &ids[2..3]).unwrap();
    mesh(&[&a, &b, &c]);
    for node in [&a, &b, &c] {
        assert_eq!(
            node.set(ids[0], "tags"),
            ["Paris", "Rome"],
            "both adds survive, the remove took what it saw"
        );
        let mut all: Vec<String> = ids.iter().map(ImageId::hex).collect();
        all.sort();
        assert_eq!(node.album("Best"), all);
    }
    // A remove of an element never seen changes nothing: B, which never
    // had Lisbon, writes its keywords without it while A adds it.
    a.mark(&[Command::add(ids[0], "tags", "Lisbon")]);
    b.mark(&[Command::set(ids[0], "tags", json!(["Rome", "Paris"]))]);
    mesh(&[&a, &b, &c]);
    for node in [&a, &b, &c] {
        assert_eq!(node.set(ids[0], "tags"), ["Lisbon", "Paris", "Rome"]);
    }
    assert!(shared::conflicts(&a.vault).unwrap().is_empty());
}

#[test]
fn losing_a_node_loses_none_of_the_folders_sets_and_free_fields() {
    let (a, b, c) = three();
    let ids = a.imports(&[("one.jpg", b"first photo"), ("two.jpg", b"second photo")]);
    a.mark(&[
        Command::add(ids[0], "tags", "Sea"),
        Command::set(ids[0], "title", json!("At the beach")),
        Command::set(ids[0], "description", json!("Low tide")),
        Command::set(ids[0], "creator", json!("Ann")),
        Command::set(ids[1], "rotation", json!(1)),
    ]);
    let (trip, _) = a.vault.create_vfolder(ROOT, "Trip").unwrap();
    let (day, _) = a.vault.create_vfolder(trip.id, "Day 1").unwrap();
    a.vault.add_to_vfolder(day.id, &ids).unwrap();
    // B learns from A, C only from B; then A is gone.
    b.sync(&a);
    drop(a);
    c.sync(&b);
    for node in [&b, &c] {
        assert_eq!(node.field(ids[0], "tags"), json!(["Sea"]));
        assert_eq!(node.field(ids[0], "title"), json!("At the beach"));
        assert_eq!(node.field(ids[0], "description"), json!("Low tide"));
        assert_eq!(node.field(ids[0], "creator"), json!("Ann"));
        assert_eq!(node.field(ids[1], "rotation"), json!(1));
        assert_eq!(node.folder_photos("Trip/Day 1"), sorted(ids.clone()));
    }
    // B and C go on without A: C's edit reaches B.
    c.mark(&[Command::set(ids[0], "title", json!("Beach"))]);
    c.vault
        .rename_vfolder(c.folder("Trip").unwrap(), "Holiday")
        .unwrap();
    c.sync(&b);
    assert_eq!(b.field(ids[0], "title"), json!("Beach"));
    assert_eq!(b.folder_photos("Holiday/Day 1"), sorted(ids));
}

#[test]
fn replication_backs_off_while_quiet_and_waits_while_busy() {
    let pace = shared::Pace::new(Duration::from_secs(30));
    assert_eq!(pace.wait(0), Duration::from_secs(30));
    assert_eq!(pace.wait(1), Duration::from_mins(1));
    assert_eq!(pace.wait(3), Duration::from_mins(4));
    assert_eq!(pace.wait(40), Duration::from_mins(8), "capped");
    assert!(pace.busy(7.0, 8));
    assert!(!pace.busy(2.0, 8));
}

#[test]
fn a_busy_machine_skips_rounds_at_most_the_cap_in_a_row() {
    let pace = shared::Pace::new(Duration::from_secs(30));
    assert_eq!(pace.max_busy_skip, shared::MAX_BUSY_SKIP);
    assert_eq!(shared::MAX_BUSY_SKIP, Duration::from_mins(5));
    let start = std::time::Instant::now();
    let mut skipping = None;
    assert!(
        !pace.skip(false, start, &mut skipping),
        "idle: the round goes"
    );
    assert!(pace.skip(true, start, &mut skipping), "busy: skipped");
    let at = |s: u64| start + Duration::from_secs(s);
    assert!(pace.skip(true, at(60), &mut skipping));
    assert!(pace.skip(true, at(299), &mut skipping));
    assert!(!pace.skip(true, at(300), &mut skipping), "5 min: one goes");
    // The count starts again after the round that went.
    assert!(pace.skip(true, at(330), &mut skipping));
    assert!(!pace.skip(true, at(630), &mut skipping));
    // A quiet moment ends the run of skips.
    assert!(pace.skip(true, at(700), &mut skipping));
    assert!(!pace.skip(false, at(710), &mut skipping));
    assert!(pace.skip(true, at(990), &mut skipping), "counted from 990");
}

#[test]
fn a_folder_id_reused_after_a_delete_never_takes_the_deleted_folders_key() {
    let (a, b, c) = three();
    let ids = a.imports(&[("one.jpg", b"first photo"), ("two.jpg", b"second photo")]);
    let (trip, _) = a.vault.create_vfolder(ROOT, "Trip").unwrap();
    mesh(&[&a, &b, &c]);
    // A deletes Trip and makes Other, which gets Trip's local id back,
    // with no publish between; apart, B puts a photo in Trip.
    a.vault.delete_vfolder(trip.id, true).unwrap();
    let (other, _) = a.vault.create_vfolder(ROOT, "Other").unwrap();
    assert_eq!(other.id, trip.id, "the vault hands the id out again");
    b.vault
        .add_to_vfolder(b.folder("Trip").unwrap(), &ids[1..])
        .unwrap();
    mesh(&[&a, &b, &c]);
    mesh(&[&a, &b, &c]);
    for node in [&a, &b, &c] {
        // Other is a new folder: B's photo went to Trip, not to it.
        assert_eq!(node.folder_photos("Other"), Vec::<ImageId>::new());
        // Trip, deleted while B filled it, stays with B's photo (an add
        // wins over a concurrent delete).
        assert_eq!(
            node.folder_photos("Trip"),
            vec![ids[1]],
            "{:?}",
            node.top_folders()
        );
    }
}

#[test]
fn a_write_is_stamped_when_made_not_when_its_node_publishes() {
    let (a, b, c) = three();
    let id = a.imports(&[("one.jpg", b"a photo")])[0];
    mesh(&[&a, &b, &c]);
    // B rates first and C after; C's node publishes first, B's later.
    b.vault
        .apply(&[Command::set(id, "rating", json!(2))], "user", None, 1)
        .unwrap();
    std::thread::sleep(Duration::from_millis(5));
    c.vault
        .apply(&[Command::set(id, "rating", json!(5))], "user", None, 1)
        .unwrap();
    shared::publish(&c.vault).unwrap();
    std::thread::sleep(Duration::from_millis(5));
    shared::publish(&b.vault).unwrap();
    mesh(&[&a, &b, &c]);
    for node in [&a, &b, &c] {
        assert_eq!(node.field(id, "rating"), json!(5), "the later edit wins");
    }
    // Each stamp carries its clock's counter beside its time.
    let docs = a.vault.shared_documents(DOCS).unwrap();
    let rating = docs
        .iter()
        .find(|(k, _)| k.ends_with("\trating"))
        .map(|(_, d)| d)
        .unwrap();
    assert!(rating["lc"].is_u64(), "{rating}");
}

fn holds_tombstone(node: &Node, key_start: &str) -> bool {
    shared::tombstones(&node.vault)
        .unwrap()
        .iter()
        .any(|k| k.starts_with(key_start))
}

#[test]
fn a_tombstone_is_kept_while_a_member_lags_and_collected_once_all_have_seen_it() {
    let (a, b, c) = three();
    let ids = a.imports(&[("one.jpg", b"first photo")]);
    let (trip, _) = a.vault.create_vfolder(ROOT, "Trip").unwrap();
    a.vault.add_to_vfolder(trip.id, &ids).unwrap();
    a.mark(&[Command::add(ids[0], "tags", "Sea")]);
    mesh(&[&a, &b, &c]);
    // A takes the photo out of Trip and the keyword off; only B hears.
    a.vault.remove_from_vfolder(trip.id, &ids).unwrap();
    a.mark(&[Command::remove(ids[0], "tags", "Sea")]);
    a.sync(&b);
    b.sync(&a);
    let link = format!("{}\t", shared::VLINK);
    let tags = format!("{}\t{}\ttags", shared::FIELD, ids[0].hex());
    for node in [&a, &b] {
        assert!(holds_tombstone(node, &link), "C lags: the unlink is kept");
        assert!(holds_tombstone(node, &tags), "C lags: the remove is kept");
    }
    // C catches up through B, and the acknowledgements travel back to A.
    c.sync(&b);
    b.sync(&a);
    mesh(&[&a, &b, &c]);
    for node in [&a, &b, &c] {
        assert!(
            shared::tombstones(&node.vault).unwrap().is_empty(),
            "{:?}",
            shared::tombstones(&node.vault)
        );
    }
    // Collected, the removals hold: nothing brings them back.
    mesh(&[&a, &b, &c]);
    for node in [&a, &b, &c] {
        assert_eq!(node.folder_photos("Trip"), Vec::<ImageId>::new());
        assert_eq!(node.set(ids[0], "tags"), Vec::<String>::new());
    }
}

#[test]
fn a_late_add_from_a_member_taken_out_is_refused_not_resurrected() {
    let (a, b, c) = three();
    let ids = a.imports(&[("one.jpg", b"first photo"), ("two.jpg", b"second photo")]);
    let (trip, _) = a.vault.create_vfolder(ROOT, "Trip").unwrap();
    a.vault.add_to_vfolder(trip.id, &ids[..1]).unwrap();
    mesh(&[&a, &b, &c]);
    // C leaves; A takes it out of the library, unlinks the photo and
    // tells B, which has not taken C out yet.
    shared::retire_member(&a.vault, &c.vault_id()).unwrap();
    a.vault.remove_from_vfolder(trip.id, &ids[..1]).unwrap();
    a.sync(&b);
    b.sync(&a);
    let link = format!("{}\t", shared::VLINK);
    assert!(!holds_tombstone(&a, &link), "A waits for no one left");
    assert!(holds_tombstone(&b, &link), "B still waits for C");
    // C, late, puts the other photo in Trip and reaches B; B relays it.
    c.vault
        .add_to_vfolder(c.folder("Trip").unwrap(), &ids[1..])
        .unwrap();
    c.sync(&b);
    b.sync(&a);
    // Neither the old add (collected on A) nor C's late one comes back.
    assert_eq!(a.folder_photos("Trip"), Vec::<ImageId>::new());
    // And C itself is refused, both ways.
    assert!(shared::sync_with(&c.vault, &a.vault).is_err());
    assert!(shared::sync_with(&a.vault, &c.vault).is_err());
    assert_eq!(a.folder_photos("Trip"), Vec::<ImageId>::new());
}

#[test]
fn a_version_and_a_stack_made_on_three_nodes_converge() {
    let (a, b, c) = three();
    let ids = a.imports(&[
        ("one.jpg", b"first photo"),
        ("two.jpg", b"second photo"),
        ("three.jpg", b"third photo"),
    ]);
    // A edits the first photo twice: a version and its continuation.
    let first = Version::new(ids[0], vec![], json!({ "exposure": 0.5 }), "user", 10);
    let second = Version::new(
        ids[0],
        vec![first.id],
        json!({ "exposure": 0.7 }),
        "user",
        11,
    );
    a.vault.add_version(&first).unwrap();
    a.vault.add_version(&second).unwrap();
    // C hears of the versions before B knows the photos: B builds a
    // stack of them once it does.
    mesh(&[&a, &b, &c]);
    let stack = b
        .vault
        .create_stack(&ids, Some(ids[0]), "user", 20)
        .unwrap();
    mesh(&[&a, &b, &c]);
    // C puts the second photo on top.
    c.vault.set_stack_top(&stack.id, &ids[1]).unwrap();
    // And expands it, which stays C's own.
    c.vault.set_stack_expanded(&stack.id, true).unwrap();
    mesh(&[&a, &b, &c]);
    for node in [&a, &b, &c] {
        let versions = node.vault.versions(&ids[0]).unwrap();
        assert_eq!(
            versions.iter().map(|v| v.id).collect::<Vec<_>>(),
            [first.id, second.id],
            "the versions and their master"
        );
        assert_eq!(versions[1].parents, [first.id]);
        assert!(versions.iter().all(|v| v.image == ids[0]));
        let held = node.vault.stack(&stack.id).unwrap().expect("the stack");
        let mut members = held.members.clone();
        members.sort();
        let mut all: Vec<String> = ids.iter().map(ImageId::hex).collect();
        all.sort();
        assert_eq!(members, all);
        assert_eq!(held.top, ids[1].hex(), "the last top written");
    }
    assert!(c.vault.stack(&stack.id).unwrap().unwrap().expanded);
    assert!(!a.vault.stack(&stack.id).unwrap().unwrap().expanded);
    for node in [&a, &b, &c] {
        assert!(shared::conflicts(&node.vault).unwrap().is_empty());
    }
}

#[test]
fn concurrent_stack_adds_both_survive_and_a_lost_node_loses_nothing() {
    let (a, b, c) = three();
    let ids = a.imports(&[
        ("one.jpg", b"first photo"),
        ("two.jpg", b"second photo"),
        ("three.jpg", b"third photo"),
        ("four.jpg", b"fourth photo"),
    ]);
    let stack = a.vault.create_stack(&ids[..2], None, "user", 10).unwrap();
    mesh(&[&a, &b, &c]);
    // Apart, B adds the third photo to the stack and C the fourth.
    let (on_b, _, _) = b
        .vault
        .group_stack(&[ids[0], ids[2]], None, "user", 11)
        .unwrap();
    let (on_c, _, _) = c
        .vault
        .group_stack(&[ids[1], ids[3]], None, "user", 12)
        .unwrap();
    assert_eq!(on_b.id, stack.id, "a stack grown keeps its id");
    assert_eq!(on_c.id, stack.id);
    // B and C reach A, then A is lost.
    b.sync(&a);
    c.sync(&a);
    b.sync(&a);
    drop(a);
    mesh(&[&b, &c]);
    for node in [&b, &c] {
        let held = node.vault.stack(&stack.id).unwrap().expect("the stack");
        let mut members = held.members.clone();
        members.sort();
        let mut all: Vec<String> = ids.iter().map(ImageId::hex).collect();
        all.sort();
        assert_eq!(members, all, "both adds survive");
        assert_eq!(node.vault.stacks().unwrap().len(), 1);
    }
    // Ungrouped on one node, it is gone on the other.
    b.vault.ungroup_stacks(&ids[..1]).unwrap();
    mesh(&[&b, &c]);
    assert!(c.vault.stacks().unwrap().is_empty());
}

/// Two nodes rate the photos apart: `a` then `b`, each photo a conflict.
fn rated_apart(a: &Node, b: &Node, ids: &[ImageId]) {
    a.mark(
        &ids.iter()
            .map(|id| Command::set(*id, "rating", json!(2)))
            .collect::<Vec<_>>(),
    );
    b.mark(
        &ids.iter()
            .map(|id| Command::set(*id, "rating", json!(5)))
            .collect::<Vec<_>>(),
    );
    a.sync(b);
    b.sync(a);
}

#[test]
fn a_conflict_is_a_decision_where_both_sides_met_and_keeping_the_other_side_replicates() {
    let a = Node::new(None);
    let b = Node::new(Some(&a.library()));
    let id = a.imports(&[("one.jpg", b"a photo")])[0];
    a.sync(&b);
    rated_apart(&a, &b, &[id]);
    // The later write wins everywhere. A, which saw both writes, shows
    // the decision. B's write reached A first and superseded A's there,
    // so B never received A's: a conflict is kept only where both sides
    // met (shared/conflicts does not travel yet).
    for node in [&a, &b] {
        assert_eq!(node.field(id, "rating"), json!(5));
    }
    let waiting = conflicts::decisions(&a.vault).unwrap();
    assert_eq!(waiting.len(), 1, "{waiting:#?}");
    let d = &waiting[0];
    assert_eq!(d["field"], "rating");
    assert_eq!(d["photo"], id.hex());
    assert_eq!(d["group"], "field:rating");
    assert_eq!(d["winner"]["value"], json!(5));
    assert_eq!(d["winner"]["node"], b.vault_id());
    assert_eq!(d["other"]["value"], json!(2));
    assert_eq!(d["other"]["node"], a.vault_id());
    assert_eq!(d["default"], "winner");
    assert!(d["winner"]["at"].as_u64().unwrap() >= d["other"]["at"].as_u64().unwrap());
    // On A, the person keeps the other side: 2 is written again.
    let decision = conflicts::decisions(&a.vault).unwrap()[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    conflicts::resolve(&a.vault, &decision, Keep::Other).unwrap();
    assert_eq!(a.field(id, "rating"), json!(2));
    assert!(conflicts::decisions(&a.vault).unwrap().is_empty());
    std::thread::sleep(Duration::from_millis(3));
    a.sync(&b);
    b.sync(&a);
    for node in [&a, &b] {
        assert_eq!(node.field(id, "rating"), json!(2), "the choice replicates");
        assert!(
            conflicts::decisions(&node.vault).unwrap().is_empty(),
            "settled on both: {:#?}",
            conflicts::decisions(&node.vault).unwrap()
        );
    }
    // Through the node's commands as well: nothing waits.
    let listed = nodes::run(&b.vault, conflicts::LIST, &json!({})).unwrap();
    assert_eq!(listed["decisions"], json!([]));
}

#[test]
fn a_batch_accept_clears_every_conflict_of_its_group() {
    let a = Node::new(None);
    let b = Node::new(Some(&a.library()));
    let ids = a.imports(&[
        ("one.jpg", b"first photo"),
        ("two.jpg", b"second photo"),
        ("three.jpg", b"third photo"),
    ]);
    a.sync(&b);
    rated_apart(&a, &b, &ids);
    // And one conflict of another group: a pick.
    a.mark(&[Command::set(ids[0], "picked", json!(true))]);
    b.mark(&[Command::set(ids[0], "picked", json!(false))]);
    a.sync(&b);
    let waiting = conflicts::decisions(&a.vault).unwrap();
    assert_eq!(waiting.len(), 4, "{waiting:#?}");
    let accepted = nodes::run(
        &a.vault,
        conflicts::ACCEPT_GROUP,
        &json!({ "group": "field:rating" }),
    )
    .unwrap();
    assert_eq!(accepted["accepted"], 3);
    let left = conflicts::decisions(&a.vault).unwrap();
    assert_eq!(left.len(), 1, "{left:#?}");
    assert_eq!(left[0]["group"], "field:picked");
    // The winners stay: the latest rating on every photo.
    for id in &ids {
        assert_eq!(a.field(*id, "rating"), json!(5));
    }
    // Keeping the winner of the last one forgets it.
    let id = left[0]["id"].as_str().unwrap();
    nodes::run(&a.vault, conflicts::RESOLVE, &json!({ "id": id })).unwrap();
    assert!(conflicts::decisions(&a.vault).unwrap().is_empty());
    assert!(conflicts::resolve(&a.vault, id, Keep::Winner).is_err());
}
