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
//! - a write made after seeing another is no conflict.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use helios_node_core::{nodes, shared};
use helios_vault::fields::Command;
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

#[test]
fn replication_backs_off_while_quiet_and_waits_while_busy() {
    let pace = shared::Pace::new(Duration::from_secs(30));
    assert_eq!(pace.wait(0), Duration::from_secs(30));
    assert_eq!(pace.wait(1), Duration::from_secs(60));
    assert_eq!(pace.wait(3), Duration::from_secs(240));
    assert_eq!(pace.wait(40), Duration::from_secs(30 * 16), "capped");
    assert!(pace.busy(7.0, 8));
    assert!(!pace.busy(2.0, 8));
}
